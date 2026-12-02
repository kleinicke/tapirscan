use tapirscan_write::{Error, Format, Options, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, zint_path};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const PUNCT: &[u8] = b" .,:/-+*#%&()!?;'\"<>=@[]_{}|~\\^`$";

fn payload(rng: &mut Rng, kind: usize, len: usize) -> Vec<u8> {
    match kind % 6 {
        0 => rng.string(DIGITS, len),
        1 => rng.string(UPPER, len),
        2 => {
            let mut all = UPPER.to_vec();
            all.extend_from_slice(LOWER);
            all.extend_from_slice(DIGITS);
            all.extend_from_slice(PUNCT);
            rng.string(&all, len)
        }
        3 => {
            // Digit runs between text force mode switches.
            let mut d = rng.string(LOWER, len / 4 + 1);
            d.extend(rng.string(DIGITS, len / 2 + 5));
            d.extend(rng.string(PUNCT, len / 4 + 1));
            d
        }
        4 => rng.string(b"\x1c\x1d\x1e\x1f\r\n\x01", len),
        _ => {
            // Printable ASCII with a few control characters: binary mode.
            let mut d = rng.string(LOWER, len);
            d.extend(rng.string(b"\x1d\x1e", 2));
            d.extend(rng.string(DIGITS, 4));
            d
        }
    }
}

fn read_back(options: &Options, data: &[u8], module: f32) -> Option<Vec<u8>> {
    let symbol = match encode(Format::HanXin, data, options) {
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
fn round_trip_versions_and_levels() {
    let mut rng = Rng::new(21);
    let mut done = 0;
    // Every version once with a level that cycles, then random options.
    for i in 0..84 * 2 {
        let version = u8::try_from(i % 84 + 1).unwrap();
        let level = u8::try_from(i / 84 + i % 4 + 1).unwrap() % 4 + 1;
        let capacity = usize::from(version) * 12;
        let len = rng.range(1, capacity.clamp(8, 120));
        let data = payload(&mut rng, i, len);
        let options = Options {
            version: Some(version),
            ecc: Some(level),
            mask: Some(u8::try_from(i % 4).unwrap()),
            ..Options::default()
        };
        let module = [3.0, 2.5, 4.0, 3.5][i % 4];
        if let Some(got) = read_back(&options, &data, module) {
            assert_eq!(got, data, "{options:?}");
            done += 1;
        }
    }
    assert!(done > 120, "{done}");
}

#[test]
fn round_trip_automatic() {
    let mut rng = Rng::new(5);
    let mut done = 0;
    for i in 0..120 {
        let len = [3, 20, 80, 200, 600][i % 5];
        let len = rng.range(1, len);
        let data = payload(&mut rng, i, len);
        let module = [3.0, 2.5, 4.0][i % 3];
        if let Some(got) = read_back(&Options::default(), &data, module) {
            assert_eq!(got, data);
            done += 1;
        }
    }
    assert_eq!(done, 120);
}

#[test]
fn round_trip_eci() {
    let mut rng = Rng::new(9);
    // ECIs the reader decodes; the 14- and 21-bit forms are checked via Zint.
    // Possible reader gap: ECI 127 (identical to Zint's symbol) is not read.
    for (i, eci) in [3u32, 26, 20, 899, 1].into_iter().enumerate() {
        let data = payload(&mut rng, 2 * i, 25);
        let options = Options {
            eci: Some(eci),
            ..Options::default()
        };
        let got = read_back(&options, &data, 4.0).unwrap();
        assert_eq!(got, data, "eci {eci}");
    }
}

#[test]
// Version 84 and some dense version 50 symbols (e.g. 800 letters at level 1) are
// identical to Zint's but not read: possible reader gap, covered by `matches_zint`.
fn large_symbols() {
    let mut rng = Rng::new(77);
    for (version, len) in [(40u8, 900), (45, 700)] {
        let data = payload(&mut rng, 2, len);
        let options = Options {
            version: Some(version),
            ecc: Some(1),
            ..Options::default()
        };
        let got = read_back(&options, &data, 3.0).unwrap();
        assert_eq!(got, data, "version {version}");
    }
}

#[test]
fn option_errors() {
    let bad = |o: Options, d: &[u8]| encode(Format::HanXin, d, &o).unwrap_err();
    assert!(matches!(
        bad(Options::default(), b""),
        Error::InvalidData(_)
    ));
    for o in [
        Options {
            ecc: Some(0),
            ..Options::default()
        },
        Options {
            ecc: Some(5),
            ..Options::default()
        },
        Options {
            version: Some(0),
            ..Options::default()
        },
        Options {
            version: Some(85),
            ..Options::default()
        },
        Options {
            mask: Some(4),
            ..Options::default()
        },
        Options {
            eci: Some(1_000_000),
            ..Options::default()
        },
    ] {
        assert!(matches!(bad(o, b"1"), Error::InvalidOption(_)));
    }
    let long = vec![b'7'; 20_000];
    assert!(matches!(bad(Options::default(), &long), Error::DataTooLong));
    // Version 1 holds 25 codewords at most.
    let options = Options {
        version: Some(1),
        ..Options::default()
    };
    assert!(matches!(bad(options, &[b'a'; 80]), Error::DataTooLong));
    // The version is raised to the requested one.
    let sym = encode(
        Format::HanXin,
        b"1",
        &Options {
            version: Some(10),
            ..Options::default()
        },
    )
    .unwrap();
    let SymbolKind::Matrix(m) = &sym.kind else {
        panic!()
    };
    assert_eq!(m.width, 41);
}

/// Zint's `--dump` rows (a trailing partial byte of up to four modules is one
/// hex digit), or `None` when Zint is not installed.
fn zint(args: &[String], data: &[u8]) -> Option<Vec<Vec<bool>>> {
    let file = tapirscan_write_roundtrip::temp_file("hanxin");
    std::fs::write(&file, data).ok()?;
    let out = std::process::Command::new(zint_path()?)
        .args(["-b", "HANXIN", "--dump", "--binary", "-i"])
        .arg(&file)
        .args(args)
        .output();
    let _ = std::fs::remove_file(&file);
    let out = out.ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let rows: Vec<Vec<bool>> = text
        .lines()
        .map(|l| {
            l.split_whitespace()
                .flat_map(|h| {
                    let v = u32::from_str_radix(h, 16).unwrap();
                    let n = h.len() * 4;
                    (0..n).map(move |i| (v >> (n - 1 - i)) & 1 == 1)
                })
                .collect()
        })
        .collect();
    // The symbol is square; the last byte of a row is padded with zeros.
    Some(rows.iter().map(|r| r[..rows.len()].to_vec()).collect())
}

/// Forced version, level and mask, and fully automatic choices (smallest
/// version, level raised into spare capacity, lowest-penalty mask), compared
/// module by module with Zint. Payloads use text, digits and the binary
/// characters; GB 18030 region modes are not produced by either side for
/// these bytes.
#[test]
fn matches_zint() {
    let mut cases: Vec<(Vec<String>, Vec<u8>, Options)> = Vec::new();
    let texts: [&[u8]; 8] = [
        b"Hello",
        b"1234567890",
        b"Han Xin test, 123! \x7f~",
        b"abc12345678901234567890xyz",
        b"A\x1dB\x1eC\x1f0123",
        b"\x80\xfe\xe9 caf\xe9 12",
        b"http://example.org/path?x=1&y=2#frag",
        b"0000000000000000000000000000000000000000000",
    ];
    for (i, data) in texts.iter().enumerate() {
        for (version, level, mask) in [
            (0u8, 0u8, 4u8),
            (3, 1, 2),
            (7, 2, 0),
            (12, 4, 3),
            (30, 3, 1),
            (45, 2, 2),
            (60, 1, 3),
            (84, 4, 0),
        ] {
            let mut args = Vec::new();
            let mut options = Options::default();
            if version != 0 && (version >= 45 || (i + usize::from(version)) % 2 == 0) {
                args.push(format!("--vers={version}"));
                options.version = Some(version);
            }
            if level != 0 && i % 3 != 0 {
                args.push(format!("--secure={level}"));
                options.ecc = Some(level);
            }
            if mask < 4 {
                args.push(format!("--mask={mask}"));
                options.mask = Some(mask);
            }
            cases.push((args, data.to_vec(), options));
        }
    }
    for eci in [26u32, 127, 128, 899, 20000] {
        cases.push((
            vec![format!("--eci={eci}"), "--mask=1".into()],
            b"ECI payload 42".to_vec(),
            Options {
                eci: Some(eci),
                mask: Some(1),
                ..Options::default()
            },
        ));
    }
    // Large versions with dense data.
    let alphabet: Vec<u8> = (b'a'..=b'z').cycle().take(800).collect();
    for (version, level) in [(50u8, 1u8), (50, 3), (84, 1)] {
        cases.push((
            vec![format!("--vers={version}"), format!("--secure={level}")],
            alphabet.clone(),
            Options {
                version: Some(version),
                ecc: Some(level),
                ..Options::default()
            },
        ));
    }
    if zint_path().is_none() {
        eprintln!("zint not available, skipping");
        return;
    }
    let mut compared = 0;
    for (args, data, options) in &cases {
        let want = zint(args, data).unwrap_or_else(|| panic!("zint failed: {args:?}"));
        let symbol = encode(Format::HanXin, data, options).unwrap();
        let SymbolKind::Matrix(m) = &symbol.kind else {
            panic!()
        };
        assert_eq!(m.height, want.len(), "{args:?} {data:?}");
        for (y, row) in want.iter().enumerate() {
            for (x, &dark) in row.iter().enumerate() {
                assert_eq!(m.get(x, y), dark, "{args:?} {data:?} module ({x},{y})");
            }
        }
        compared += 1;
    }
    eprintln!("{compared} symbols identical to Zint");
}

/// GB 18030 text: region 1 (including the A1-A3 and A8A1-A8C0 subsets),
/// region 2, other double-byte and four-byte characters, mixed with ASCII and
/// lone high bytes.
fn gb18030(rng: &mut Rng, len: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pick = |lo: usize, hi: usize| u8::try_from(rng.range(lo, hi)).unwrap();
    while out.len() < len {
        match pick(0, 9) {
            0 | 1 => out.extend([pick(0xB0, 0xD7), pick(0xA1, 0xFE)]),
            2 => out.extend([pick(0xD8, 0xF7), pick(0xA1, 0xFE)]),
            3 => out.extend([pick(0xA1, 0xA3), pick(0xA1, 0xFE)]),
            4 => out.extend([0xA8, pick(0xA1, 0xC0)]),
            5 => {
                let lo = pick(0x40, 0xFD);
                out.extend([pick(0x81, 0xA0), if lo == 0x7F { 0x80 } else { lo }]);
            }
            6 => out.extend([
                pick(0x81, 0xFE),
                pick(0x30, 0x39),
                pick(0x81, 0xFE),
                pick(0x30, 0x39),
            ]),
            7 => out.extend(b"Hx 2024: "),
            8 => out.extend(*b"1234567"),
            _ => out.push(pick(0x80, 0xFF)),
        }
    }
    out
}

/// GB 18030 region, double-byte and four-byte modes against Zint's
/// `--fullmultibyte`, and read back byte for byte.
#[test]
fn multibyte_matches_zint_and_reads() {
    if zint_path().is_none() {
        eprintln!("zint not available, skipping");
        return;
    }
    let mut rng = Rng::new(77);
    let (mut compared, mut read_ok, mut misread) = (0, 0, Vec::new());
    for i in 0..120usize {
        let data = gb18030(&mut rng, 1 + i % 40 * 3);
        let mut args = vec!["--fullmultibyte".to_string()];
        let mut options = Options {
            multibyte: true,
            ..Options::default()
        };
        if i % 4 == 1 {
            args.push(format!("--secure={}", 1 + i % 4));
            options.ecc = Some(u8::try_from(1 + i % 4).unwrap());
        }
        if i % 5 == 2 {
            args.push(format!("--mask={}", i % 4));
            options.mask = Some(u8::try_from(i % 4).unwrap());
        }
        let want = zint(&args, &data).unwrap_or_else(|| panic!("zint failed: {args:?}"));
        let symbol = encode(Format::HanXin, &data, &options).unwrap();
        let SymbolKind::Matrix(m) = &symbol.kind else {
            panic!()
        };
        let same = m.height == want.len()
            && want
                .iter()
                .enumerate()
                .all(|(y, row)| row.iter().enumerate().all(|(x, &d)| m.get(x, y) == d));
        assert!(same, "differs from zint: {args:?} {data:02x?}");
        compared += 1;
        let found = read(&symbol, 4.0);
        let got = found.first().map(|b| {
            b.payload_bytes
                .clone()
                .unwrap_or_else(|| b.text.clone().into_bytes())
        });
        if got.as_deref() == Some(&data[..]) {
            read_ok += 1;
        } else {
            misread.push((data.clone(), got));
        }
    }
    // ECI 32 turns the Chinese modes on without the option.
    let data = gb18030(&mut rng, 30);
    let a = encode(
        Format::HanXin,
        &data,
        &Options {
            eci: Some(32),
            ..Options::default()
        },
    )
    .unwrap();
    let b = encode(
        Format::HanXin,
        &data,
        &Options {
            eci: Some(32),
            multibyte: true,
            ..Options::default()
        },
    )
    .unwrap();
    assert_eq!(a.kind, b.kind);
    eprintln!("multibyte: {compared} identical to Zint, {read_ok} read back exactly");
    for (data, got) in misread.iter().take(5) {
        eprintln!("  not read back: {data:02x?} -> {got:02x?}");
    }
    assert!(
        misread.is_empty(),
        "{} of {compared} not read back",
        misread.len()
    );
}
