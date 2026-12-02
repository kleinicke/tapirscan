use std::process::Command;
use tapirscan_write::{BitMatrix, Format, Options, StructuredAppend, Symbol, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, zint_path};

const UPPER: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789 _,;!?";

/// rMQR sizes in module rows, by size index.
const RMQR_ROWS: [u8; 32] = [
    7, 7, 7, 7, 7, 9, 9, 9, 9, 9, 11, 11, 11, 11, 11, 11, 13, 13, 13, 13, 13, 13, 15, 15, 15, 15,
    15, 17, 17, 17, 17, 17,
];
/// rMQR sizes in module columns, by size index.
const RMQR_COLUMNS: [u8; 32] = [
    43, 59, 77, 99, 139, 43, 59, 77, 99, 139, 27, 43, 59, 77, 99, 139, 27, 43, 59, 77, 99, 139, 43,
    59, 77, 99, 139, 43, 59, 77, 99, 139,
];

fn matrix(symbol: &Symbol) -> &BitMatrix {
    match &symbol.kind {
        SymbolKind::Matrix(m) => m,
        _ => panic!("not a matrix symbol"),
    }
}

fn payload(b: &tapirscan::Barcode) -> Vec<u8> {
    b.payload_bytes
        .clone()
        .unwrap_or_else(|| b.text.clone().into_bytes())
}

/// Encode, read back and require exactly the same payload.
fn check(format: Format, data: &[u8], options: &Options, module: f32) -> tapirscan::Barcode {
    let symbol = encode(format, data, options).unwrap_or_else(|e| {
        panic!(
            "{format} {options:?} {:?}: {e}",
            String::from_utf8_lossy(data)
        )
    });
    let found = read(&symbol, module);
    assert_eq!(
        found.len(),
        1,
        "{format} {options:?}: {} codes read for {:?}",
        found.len(),
        String::from_utf8_lossy(data)
    );
    assert_eq!(
        payload(&found[0]),
        data,
        "{format} {options:?} {}x{}",
        matrix(&symbol).width,
        matrix(&symbol).height
    );
    found.into_iter().next().unwrap()
}

fn mixed(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < len {
        let n = rng.range(1, 12).min(len - out.len());
        out.extend(match rng.range(0, 3) {
            0 => rng.string(DIGITS, n),
            1 => rng.string(UPPER, n),
            2 => rng.string(LOWER, n),
            _ => rng.bytes(n),
        });
    }
    out
}

#[test]
fn qr_every_version_and_level() {
    let mut rng = Rng::new(10);
    for version in 1..=40u8 {
        for ecc in 0..4u8 {
            let len = 3 * usize::from(version) + 5;
            let data = mixed(&mut rng, len);
            let mut options = Options::default();
            options.version = Some(version);
            options.ecc = Some(ecc);
            let symbol = encode(Format::QrCode, &data, &options).unwrap();
            assert_eq!(matrix(&symbol).width, 17 + 4 * usize::from(version));
            check(Format::QrCode, &data, &options, 2.0);
        }
    }
}

#[test]
fn qr_every_mask() {
    let mut rng = Rng::new(11);
    for version in [1u8, 2, 6, 7, 14, 27, 40] {
        for mask in 0..8u8 {
            let data = mixed(&mut rng, (8 + 2 * usize::from(version)).min(40));
            let mut options = Options::default();
            options.version = Some(version);
            options.mask = Some(mask);
            check(Format::QrCode, &data, &options, 2.5);
        }
    }
}

#[test]
fn qr_smallest_version_and_full_symbols() {
    let mut rng = Rng::new(12);
    for ecc in 0..4u8 {
        let mut options = Options::default();
        options.ecc = Some(ecc);
        // The longest numeric payload of every few versions fills the symbol.
        for len in [1usize, 17, 34, 58, 101, 202, 427, 800, 1500, 2000] {
            let data = rng.string(DIGITS, len);
            check(Format::QrCode, &data, &options, 2.0);
        }
    }
    let max = vec![b'7'; 7089];
    let mut options = Options::default();
    options.ecc = Some(0);
    let symbol = encode(Format::QrCode, &max, &options).unwrap();
    assert_eq!(matrix(&symbol).width, 177);
    assert!(encode(Format::QrCode, &vec![b'7'; 7090], &options).is_err());
    assert!(encode(Format::QrCode, b"", &options).is_err());
    let mut too_small = Options::default();
    too_small.version = Some(1);
    assert!(encode(Format::QrCode, &[b'a'; 30], &too_small).is_err());
}

#[test]
fn qr_modes() {
    let mut rng = Rng::new(13);
    for i in 0..60 {
        let n = rng.range(1, 150);
        let data = match i % 5 {
            0 => rng.string(DIGITS, n),
            1 => rng.string(UPPER, n),
            2 => rng.string(LOWER, n),
            3 => rng.bytes(n),
            _ => mixed(&mut rng, n),
        };
        let mut options = Options::default();
        options.ecc = Some(u8::try_from(i % 4).unwrap());
        check(Format::QrCode, &data, &options, [2.0, 3.0, 2.5][i % 3]);
    }
}

#[test]
fn qr_eci() {
    // Assigned designators the reader knows; larger ones use the 2- and 3-byte
    // designator forms, which the reader does not report (unassigned values).
    for eci in [2u32, 3, 4, 9, 13, 20, 22, 26, 27, 28, 29, 30, 170, 899] {
        let data = b"ECI test 12345".to_vec();
        let mut options = Options::default();
        options.eci = Some(eci);
        check(Format::QrCode, &data, &options, 2.0);
    }
    let found = check(
        Format::QrCode,
        "ECI \u{e4}\u{20ac}".as_bytes(),
        &{
            let mut o = Options::default();
            o.eci = Some(26);
            o
        },
        2.0,
    );
    assert_eq!(found.text, "ECI \u{e4}\u{20ac}");
    for eci in [127u32, 128, 16_383, 16_384, 999_999] {
        let mut options = Options::default();
        options.eci = Some(eci);
        let symbol = encode(Format::QrCode, b"x", &options).unwrap();
        assert_eq!(matrix(&symbol).width, 21);
    }
    let mut options = Options::default();
    options.eci = Some(1_000_000);
    assert!(encode(Format::QrCode, b"x", &options).is_err());
}

#[test]
fn qr_gs1() {
    let mut options = Options::default();
    options.gs1 = true;
    for input in [
        "(01)09501101530003",
        "(01)09501101530003(17)250101(10)AB%C",
        "(01)09501101530003(10)ABC123(21)XYZ",
        "(01)09501101530003(3103)000123(10)lower case ok",
        "(01)09501101530003(10)12345678901234567890(21)99",
    ] {
        let symbol = encode(Format::QrCode, input.as_bytes(), &options).unwrap();
        let found = read(&symbol, 2.5);
        assert_eq!(found.len(), 1, "{input}");
        assert_eq!(found[0].gs1, Some(true), "{input}");
        let digits = input.replace(['(', ')'], "");
        let text = found[0].text.replace('\u{1d}', "");
        assert_eq!(text, digits, "{input}");
    }
}

#[test]
fn qr_structured_append() {
    for (index, count, id) in [
        (1u8, 2u8, 0x34u16),
        (2, 2, 0x34),
        (5, 16, 0x00AB),
        (16, 16, 7),
    ] {
        let mut options = Options::default();
        options.structured_append = Some(StructuredAppend::new(index, count, id));
        let data = b"part of a sequence 0123".to_vec();
        let found = check(Format::QrCode, &data, &options, 2.0);
        let sa = found.structured_append.expect("structured append");
        assert_eq!(
            (sa.index, sa.count),
            (usize::from(index), usize::from(count))
        );
        assert_eq!(sa.parity, Some(u8::try_from(id & 0xff).unwrap()));
    }
    for (index, count, id) in [(0u8, 2u8, 0u16), (3, 2, 0), (1, 1, 0), (1, 17, 0)] {
        let mut options = Options::default();
        options.structured_append = Some(StructuredAppend::new(index, count, id));
        assert!(encode(Format::QrCode, b"x", &options).is_err());
    }
    // The parity byte is one byte wide.
    let mut options = Options::default();
    options.structured_append = Some(StructuredAppend::new(1, 2, 0x1234));
    assert!(matches!(
        encode(Format::QrCode, b"x", &options),
        Err(tapirscan_write::Error::InvalidOption(_))
    ));
}

#[test]
fn micro_qr_every_symbol() {
    let mut rng = Rng::new(20);
    // (version, ecc, longest payload kinds that fit)
    for (version, ecc) in [
        (1u8, None),
        (1, Some(0)),
        (2, Some(0)),
        (2, Some(1)),
        (3, Some(0)),
        (3, Some(1)),
        (4, Some(0)),
        (4, Some(1)),
        (4, Some(2)),
    ] {
        for kind in 0..3 {
            for mask in [None, Some(0u8), Some(1), Some(2), Some(3)] {
                let n = match version {
                    1 => 4,
                    2 => 5,
                    3 => 6,
                    _ => 8,
                };
                let data = match kind {
                    0 => rng.string(DIGITS, n),
                    1 if version >= 2 => rng.string(UPPER, n - 1),
                    2 if version >= 3 => rng.string(LOWER, n - 2),
                    _ => rng.string(DIGITS, 2),
                };
                let mut options = Options::default();
                options.version = Some(version);
                options.ecc = ecc;
                options.mask = mask;
                let symbol = encode(Format::MicroQrCode, &data, &options).unwrap();
                assert_eq!(matrix(&symbol).width, 9 + 2 * usize::from(version));
                check(Format::MicroQrCode, &data, &options, 3.0);
            }
        }
    }
    // Capacity edges: the largest numeric payloads.
    for (version, ecc, digits) in [
        (1u8, 0u8, 5usize),
        (2, 0, 10),
        (2, 1, 8),
        (3, 0, 23),
        (3, 1, 18),
        (4, 0, 35),
        (4, 1, 30),
        (4, 2, 21),
    ] {
        let data = rng.string(DIGITS, digits);
        let mut options = Options::default();
        options.version = Some(version);
        options.ecc = Some(ecc);
        check(Format::MicroQrCode, &data, &options, 3.0);
        let longer = rng.string(DIGITS, digits + 1);
        assert!(encode(Format::MicroQrCode, &longer, &options).is_err());
    }
    // Automatic version choice.
    let o = Options::default();
    for (len, width) in [
        (5usize, 11usize),
        (6, 13),
        (8, 13),
        (9, 15),
        (18, 15),
        (19, 17),
        (30, 17),
    ] {
        let data = rng.string(DIGITS, len);
        let symbol = encode(Format::MicroQrCode, &data, &o).unwrap();
        assert_eq!(matrix(&symbol).width, width, "{len} digits");
    }
    let mut gs1 = Options::default();
    gs1.gs1 = true;
    assert!(encode(Format::MicroQrCode, b"1", &gs1).is_err());
    assert!(
        encode(Format::MicroQrCode, b"1", &{
            let mut o = Options::default();
            o.ecc = Some(3);
            o
        })
        .is_err()
    );
}

#[test]
fn rmqr_every_size_and_level() {
    let mut rng = Rng::new(30);
    for version in 0..32usize {
        for ecc in [1u8, 3] {
            let mut data = mixed(&mut rng, 1 + version / 8);
            let mut options = Options::default();
            options.rows = Some(RMQR_ROWS[version]);
            options.columns = Some(RMQR_COLUMNS[version]);
            options.ecc = Some(ecc);
            if encode(Format::RmQrCode, &data, &options).is_err() {
                data = rng.string(DIGITS, 2);
            }
            let symbol = encode(Format::RmQrCode, &data, &options).unwrap();
            let m = matrix(&symbol);
            assert_eq!(m.height % 2, 1);
            check(Format::RmQrCode, &data, &options, 3.0);
        }
    }
}

#[test]
fn rmqr_full_symbols() {
    let mut rng = Rng::new(31);
    for version in 0..32usize {
        for ecc in [1u8, 3] {
            let mut options = Options::default();
            options.rows = Some(RMQR_ROWS[version]);
            options.columns = Some(RMQR_COLUMNS[version]);
            options.ecc = Some(ecc);
            // Longest numeric payload that still fits.
            let mut len = 1;
            while encode(Format::RmQrCode, &vec![b'1'; len + 1], &options).is_ok() {
                len += 1;
            }
            let data = rng.string(DIGITS, len);
            check(Format::RmQrCode, &data, &options, 3.0);
        }
    }
}

#[test]
fn rmqr_default_size_eci_gs1() {
    let one = encode(Format::RmQrCode, b"1", &Options::default()).unwrap();
    assert_eq!((matrix(&one).width, matrix(&one).height), (27, 11));
    let found = check(
        Format::RmQrCode,
        b"eci",
        &{
            let mut o = Options::default();
            o.eci = Some(26);
            o
        },
        3.0,
    );
    println!("rmqr eci text {:?}", found.text);
    let mut gs1 = Options::default();
    gs1.gs1 = true;
    let symbol = encode(Format::RmQrCode, b"(01)09501101530003(10)ABC", &gs1).unwrap();
    let found = read(&symbol, 3.0);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].gs1, Some(true));
    let mut sa = Options::default();
    sa.structured_append = Some(StructuredAppend::new(1, 2, 0));
    assert!(encode(Format::RmQrCode, b"1", &sa).is_err());
    assert!(encode(Format::RmQrCode, &[b'1'; 400], &Options::default()).is_err());
}

// ------------------------------------------------------------- Zint reference

/// Matrix rows printed by `zint --dump` (hexadecimal, bit-packed rows).
fn zint_matrix(exe: &str, args: &[String], data: &[u8], width: usize) -> Option<Vec<Vec<bool>>> {
    let out = Command::new(exe)
        .args(args)
        .arg("--dump")
        .arg("-d")
        .arg(String::from_utf8_lossy(data).as_ref())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let rows: Vec<Vec<bool>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let bits: Vec<bool> = l
                .split_whitespace()
                .flat_map(|h| {
                    let v = u32::from_str_radix(h, 16).unwrap();
                    let n = h.len() * 4;
                    (0..n).rev().map(move |i| (v >> i) & 1 == 1)
                })
                .collect();
            bits[..width].to_vec()
        })
        .collect();
    Some(rows)
}

/// Compare our symbol with Zint's; returns true when identical.
fn same_as_zint(
    exe: &str,
    format: Format,
    args: &[String],
    data: &[u8],
    options: &Options,
) -> bool {
    let symbol = encode(format, data, options).unwrap();
    let m = matrix(&symbol);
    let Some(rows) = zint_matrix(exe, args, data, m.width) else {
        panic!("zint failed for {args:?}");
    };
    rows.len() == m.height
        && rows
            .iter()
            .enumerate()
            .all(|(y, r)| (0..m.width).all(|x| r[x] == m.get(x, y)))
}

#[test]
fn zint_qr_forced_version_level_mask() {
    let Some(exe) = zint_path() else {
        eprintln!("zint not found, skipping");
        return;
    };
    let mut rng = Rng::new(40);
    let (mut total, mut same) = (0, 0);
    let mut differing = Vec::new();
    for version in 1..=40u8 {
        for ecc in 0..4u8 {
            let mask = u8::try_from((usize::from(version) + usize::from(ecc)) % 8).unwrap();
            let len = 2 * usize::from(version) + 3;
            for data in [
                rng.string(DIGITS, len * 2),
                rng.string(UPPER, len),
                rng.string(LOWER, len),
            ] {
                // Pure single-mode payloads: all optimal segmentations coincide.
                let mut options = Options::default();
                options.version = Some(version);
                options.ecc = Some(ecc);
                options.mask = Some(mask);
                let args = [
                    "-b".to_string(),
                    "58".to_string(),
                    format!("--vers={version}"),
                    format!("--secure={}", ecc + 1),
                    format!("--mask={mask}"),
                ];
                total += 1;
                if same_as_zint(exe, Format::QrCode, &args, &data, &options) {
                    same += 1;
                } else {
                    differing.push((
                        version,
                        ecc,
                        mask,
                        String::from_utf8_lossy(&data).into_owned(),
                    ));
                }
            }
        }
    }
    println!("QR forced: {same}/{total} identical to zint");
    assert!(differing.is_empty(), "{differing:?}");
}

#[test]
fn zint_qr_automatic_mask() {
    let Some(exe) = zint_path() else {
        return;
    };
    // Zint scores masks with its own penalty rules, so the chosen mask can differ
    // from ours (the standard's rules); the symbol must still be identical to
    // Zint's with that mask forced.
    let mut rng = Rng::new(41);
    let (mut total, mut same) = (0, 0);
    for version in 1..=40u8 {
        for ecc in 0..4u8 {
            let data = rng.string(UPPER, 3 * usize::from(version) + 4);
            let mut options = Options::default();
            options.version = Some(version);
            options.ecc = Some(ecc);
            let args = [
                "-b".to_string(),
                "58".to_string(),
                format!("--vers={version}"),
                format!("--secure={}", ecc + 1),
            ];
            total += 1;
            if same_as_zint(exe, Format::QrCode, &args, &data, &options) {
                same += 1;
                continue;
            }
            let forced = (0..8u8).any(|mask| {
                let mut o = options.clone();
                o.mask = Some(mask);
                same_as_zint(exe, Format::QrCode, &args, &data, &o)
            });
            assert!(forced, "v{version} ecc{ecc} differs beyond the mask");
        }
    }
    println!("QR automatic mask: {same}/{total} identical to zint");
}

#[test]
fn zint_micro_qr() {
    let Some(exe) = zint_path() else {
        return;
    };
    let mut rng = Rng::new(42);
    let mut bad = Vec::new();
    let mut total = 0;
    for (version, ecc) in [
        (1u8, 0u8),
        (2, 0),
        (2, 1),
        (3, 0),
        (3, 1),
        (4, 0),
        (4, 1),
        (4, 2),
    ] {
        for kind in 0..3 {
            for mask in 0..4u8 {
                let data = match kind {
                    0 => rng.string(DIGITS, 3),
                    1 if version >= 2 => rng.string(UPPER, 3),
                    2 if version >= 3 => rng.string(LOWER, 3),
                    _ => rng.string(DIGITS, 2),
                };
                let mut options = Options::default();
                options.version = Some(version);
                options.ecc = Some(ecc);
                options.mask = Some(mask);
                let args = [
                    "-b".to_string(),
                    "97".to_string(),
                    format!("--vers={version}"),
                    format!("--secure={}", ecc + 1),
                    format!("--mask={mask}"),
                ];
                total += 1;
                if !same_as_zint(exe, Format::MicroQrCode, &args, &data, &options) {
                    bad.push((
                        version,
                        ecc,
                        mask,
                        String::from_utf8_lossy(&data).into_owned(),
                    ));
                }
            }
        }
    }
    println!(
        "Micro QR forced: {}/{total} identical to zint",
        total - bad.len()
    );
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn zint_rmqr() {
    let Some(exe) = zint_path() else {
        return;
    };
    let mut rng = Rng::new(43);
    let mut bad = Vec::new();
    let mut total = 0;
    for version in 0..32usize {
        for (ecc, secure) in [(1u8, 2u8), (3, 4)] {
            for data in [
                rng.string(DIGITS, 4),
                rng.string(UPPER, 3),
                rng.string(LOWER, 2),
            ] {
                let mut options = Options::default();
                options.rows = Some(RMQR_ROWS[version]);
                options.columns = Some(RMQR_COLUMNS[version]);
                options.ecc = Some(ecc);
                let args = [
                    "-b".to_string(),
                    "145".to_string(),
                    format!("--vers={}", version + 1),
                    format!("--secure={secure}"),
                ];
                total += 1;
                if !same_as_zint(exe, Format::RmQrCode, &args, &data, &options) {
                    bad.push((version, ecc, String::from_utf8_lossy(&data).into_owned()));
                }
            }
        }
    }
    println!(
        "rMQR forced: {}/{total} identical to zint",
        total - bad.len()
    );
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn zint_qr_eci_gs1_structured_append() {
    let Some(exe) = zint_path() else {
        return;
    };
    let base = |version: u8| {
        vec![
            "-b".to_string(),
            "58".to_string(),
            format!("--vers={version}"),
            "--secure=2".to_string(),
            "--mask=3".to_string(),
        ]
    };
    let options = |o: Options| {
        let mut options = o;
        options.version = Some(5);
        options.ecc = Some(1);
        options.mask = Some(3);
        options
    };
    let mut bad = Vec::new();
    for eci in [3u32, 26, 127, 899, 16_384] {
        let mut args = base(5);
        args.push(format!("--eci={eci}"));
        let o = options({
            let mut o = Options::default();
            o.eci = Some(eci);
            o
        });
        if !same_as_zint(exe, Format::QrCode, &args, b"ABC 123 xyz", &o) {
            bad.push(format!("eci {eci}"));
        }
    }
    for (index, count, id) in [(1u8, 2u8, 0u16), (2, 2, 77), (7, 16, 255)] {
        let mut args = base(5);
        args.push(format!("--structapp={index},{count},{id}"));
        let o = options({
            let mut o = Options::default();
            o.structured_append = Some(StructuredAppend::new(index, count, id));
            o
        });
        if !same_as_zint(exe, Format::QrCode, &args, b"ABC 123 xyz", &o) {
            bad.push(format!("structapp {index},{count},{id}"));
        }
    }
    for data in [
        "(01)09501101530003(10)ABC123",
        "(01)09501101530003(17)250101(10)AB%C",
        "(01)09501101530003(3103)000123(21)x",
    ] {
        let mut args = base(5);
        args.extend(["--gs1", "--gs1parens", "--gs1nocheck"].map(String::from));
        let o = options({
            let mut o = Options::default();
            o.gs1 = true;
            o
        });
        if !same_as_zint(exe, Format::QrCode, &args, data.as_bytes(), &o) {
            bad.push(format!("gs1 {data}"));
        }
    }
    println!("QR eci/structapp/gs1 differing from zint: {bad:?}");
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn zint_qr_mixed_modes_report() {
    let Some(exe) = zint_path() else {
        return;
    };
    // Mixed-mode payloads: optimal segmentations can tie, so only report.
    let mut rng = Rng::new(44);
    let (mut total, mut same) = (0, 0);
    for version in [3u8, 10, 20, 30, 40] {
        for _ in 0..8 {
            let data: Vec<u8> = {
                let mut d = rng.string(LOWER, 6);
                d.extend(rng.string(DIGITS, 15));
                d.extend(rng.string(UPPER, 12));
                d
            };
            let mut options = Options::default();
            options.version = Some(version);
            options.ecc = Some(1);
            options.mask = Some(2);
            let args = [
                "-b".to_string(),
                "58".to_string(),
                format!("--vers={version}"),
                "--secure=2".to_string(),
                "--mask=2".to_string(),
            ];
            total += 1;
            same += usize::from(same_as_zint(exe, Format::QrCode, &args, &data, &options));
        }
    }
    println!("QR mixed-mode: {same}/{total} identical to zint");
}

// ------------------------------------------------------------------ Kanji

/// Shift JIS text: Kanji-mode pairs (both lead ranges, trail bytes on both
/// sides of 0x7F) mixed in some cases with ASCII.
/// Random Shift JIS text. `assigned` keeps to rows where every JIS X 0208
/// position is a character (0x89-0x97, 0x99-0x9F, 0xE0-0xE9), so the reader
/// can map it to Unicode; otherwise any valid lead and trail byte.
fn sjis(rng: &mut Rng, len: usize, ascii: bool, assigned: bool) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < len {
        let c = rng.range(0, 9);
        if ascii && c >= 7 {
            out.extend(rng.string(if c == 7 { DIGITS } else { UPPER }, 3));
            continue;
        }
        let lead = match (c.is_multiple_of(3), assigned) {
            (true, false) => rng.range(0xE0, 0xEA),
            (true, true) => rng.range(0xE0, 0xE9),
            (false, false) => rng.range(0x81, 0x9F),
            (false, true) => match rng.range(0x89, 0x9E) {
                0x98 => 0x9F,
                l => l,
            },
        };
        let mut trail = rng.range(0x40, 0xFC);
        if trail == 0x7F {
            trail = 0x80;
        }
        out.extend([u8::try_from(lead).unwrap(), u8::try_from(trail).unwrap()]);
    }
    out
}

/// `zint --binary --fullmultibyte` with the payload from a file.
fn zint_binary(exe: &str, args: &[String], data: &[u8], width: usize) -> Option<Vec<Vec<bool>>> {
    let file = tapirscan_write_roundtrip::temp_file("qr-kanji");
    std::fs::write(&file, data).ok()?;
    let out = Command::new(exe)
        .args(args)
        .args(["--binary", "--fullmultibyte", "--dump", "-i"])
        .arg(&file)
        .output();
    let _ = std::fs::remove_file(&file);
    let out = out.ok()?;
    if !out.status.success() {
        return None;
    }
    let rows = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let bits: Vec<bool> = l
                .split_whitespace()
                .flat_map(|h| {
                    let v = u32::from_str_radix(h, 16).unwrap();
                    let n = h.len() * 4;
                    (0..n).rev().map(move |i| (v >> i) & 1 == 1)
                })
                .collect();
            bits[..width].to_vec()
        })
        .collect();
    Some(rows)
}

/// Kanji mode in QR, Micro QR M3/M4 and rMQR: pure Kanji payloads (where all
/// optimal segmentations coincide) must equal Zint's full multibyte symbols;
/// mixed payloads are reported. Every symbol must read back exactly.
#[test]
fn kanji_modes() {
    let exe = zint_path();
    let mut rng = Rng::new(88);
    let (mut same, mut total, mut mixed_same, mut mixed_total) = (0, 0, 0, 0);
    let mut unread = Vec::new();
    let cases: Vec<(Format, &str, Option<u8>, usize)> = (1..=40u8)
        .map(|v| (Format::QrCode, "58", Some(v), 3 * usize::from(v)))
        .chain([
            (Format::MicroQrCode, "97", Some(3), 4),
            (Format::MicroQrCode, "97", Some(4), 6),
        ])
        .chain((0..32u8).map(|v| (Format::RmQrCode, "145", Some(v), 3)))
        .collect();
    for (format, barcode, version, len) in cases {
        for (ascii, assigned) in [(false, false), (false, true), (true, true)] {
            let data = sjis(&mut rng, len, ascii, assigned);
            let rmqr = format == Format::RmQrCode;
            let size = version.map(usize::from);
            let mut options = Options::default();
            options.version = if rmqr { None } else { version };
            options.rows = size.filter(|_| rmqr).map(|v| RMQR_ROWS[v]);
            options.columns = size.filter(|_| rmqr).map(|v| RMQR_COLUMNS[v]);
            options.multibyte = true;
            options.ecc = Some(1);
            options.mask = match format {
                Format::QrCode => Some(2),
                Format::MicroQrCode => Some(1),
                _ => None,
            };
            let symbol = match encode(format, &data, &options) {
                Ok(s) => s,
                Err(tapirscan_write::Error::DataTooLong) => continue,
                Err(e) => panic!("{format} {version:?}: {e}"),
            };
            let found = read(&symbol, 4.0);
            if assigned && (found.len() != 1 || payload(&found[0]) != data) {
                unread.push((format, version, data.clone(), found.first().map(payload)));
            }
            let plain = encode(format, &data, &{
                let mut o = options.clone();
                o.multibyte = false;
                o
            });
            if let Ok(plain) = plain {
                let (a, b) = (matrix(&symbol), matrix(&plain));
                assert!(a.width * a.height <= b.width * b.height || version.is_some());
            }
            let Some(exe) = exe else { continue };
            let v = match format {
                Format::RmQrCode => version.unwrap() + 1,
                _ => version.unwrap(),
            };
            let mut args = vec![
                "-b".to_string(),
                barcode.to_string(),
                format!("--vers={v}"),
                "--secure=2".to_string(),
            ];
            if let Some(mask) = options.mask {
                args.push(format!("--mask={mask}"));
            }
            let m = matrix(&symbol);
            let equal = zint_binary(exe, &args, &data, m.width).is_some_and(|rows| {
                rows.len() == m.height
                    && rows
                        .iter()
                        .enumerate()
                        .all(|(y, r)| (0..m.width).all(|x| r[x] == m.get(x, y)))
            });
            if ascii {
                mixed_total += 1;
                mixed_same += usize::from(equal);
            } else {
                total += 1;
                same += usize::from(equal);
                assert!(equal, "{format} v{v}: differs from zint for {data:02x?}");
            }
        }
    }
    println!("Kanji: {same}/{total} pure identical to zint, mixed {mixed_same}/{mixed_total}");
    for u in &unread {
        println!("  not read back: {u:02x?}");
    }
    assert!(unread.is_empty(), "{} symbols not read back", unread.len());
}
