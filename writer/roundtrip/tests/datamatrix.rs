use std::process::Command;
use tapirscan_write::{
    Format, Options, QuietZone, Shape, StructuredAppend, Symbol, SymbolKind, encode, render,
};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, read_image};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz 0123456789";
const X12: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789*>\r";
const EDIFACT: &[u8] = b" !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^";

/// Every Data Matrix size as (rows, columns): squares, rectangles, then DMRE.
fn datamatrix_sizes() -> Vec<(u8, u8)> {
    let mut sizes: Vec<(u8, u8)> = (10..=26u8).step_by(2).map(|n| (n, n)).collect();
    sizes.extend(
        [
            32, 36, 40, 44, 48, 52, 64, 72, 80, 88, 96, 104, 120, 132, 144,
        ]
        .map(|n| (n, n)),
    );
    sizes.extend([(8, 18), (8, 32), (12, 26), (12, 36), (16, 36), (16, 48)]);
    sizes.extend([
        (8, 48),
        (8, 64),
        (8, 80),
        (8, 96),
        (8, 120),
        (8, 144),
        (12, 64),
        (12, 88),
        (16, 64),
        (20, 36),
        (20, 44),
        (20, 64),
        (22, 48),
        (24, 48),
        (24, 64),
        (26, 40),
        (26, 48),
        (26, 64),
    ]);
    sizes
}

/// Options that force the size at `index` in [`datamatrix_sizes`].
fn size_options(index: usize, (rows, columns): (u8, u8)) -> Options {
    Options {
        rows: Some(rows),
        columns: Some(columns),
        dmre: index >= 30,
        ..Options::default()
    }
}

fn dm(data: &[u8], options: &Options) -> Symbol {
    encode(Format::DataMatrix, data, options)
        .unwrap_or_else(|e| panic!("encode {:?}: {e}", String::from_utf8_lossy(data)))
}

/// Read `symbol` and assert exactly the payload comes back; returns the barcode.
fn expect(symbol: &Symbol, data: &[u8], module: f32) -> tapirscan::Barcode {
    let found = read(symbol, module);
    assert_eq!(
        found.len(),
        1,
        "{} bytes at {module} px: {} barcodes",
        data.len(),
        found.len()
    );
    let b = &found[0];
    match &b.payload_bytes {
        Some(bytes) => assert_eq!(bytes, data, "payload at {module} px"),
        None => assert_eq!(b.text.as_bytes(), data, "text at {module} px"),
    }
    found.into_iter().next().unwrap()
}

/// The longest prefix of `pool` that encodes at the given options.
fn fill(pool: &[u8], options: &Options) -> Vec<u8> {
    let (mut lo, mut hi) = (1, pool.len());
    if encode(Format::DataMatrix, &pool[..lo], options).is_err() {
        return Vec::new();
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if encode(Format::DataMatrix, &pool[..mid], options).is_ok() {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    pool[..lo].to_vec()
}

fn printable(rng: &mut Rng, len: usize) -> Vec<u8> {
    (0..len)
        .map(|_| u8::try_from(rng.range(32, 126)).unwrap())
        .collect()
}

#[test]
fn every_size_near_capacity() {
    let sizes = datamatrix_sizes();
    assert_eq!(sizes.len(), 48);
    let mut rng = Rng::new(10);
    for (index, &(rows, cols)) in sizes.iter().enumerate() {
        let options = size_options(index, (rows, cols));
        let pools = [
            rng.string(DIGITS, 3300),
            rng.string(UPPER, 3300),
            printable(&mut rng, 3300),
            rng.bytes(3300),
        ];
        for (k, pool) in pools.iter().enumerate() {
            let data = fill(pool, &options);
            assert!(!data.is_empty(), "size {index} kind {k}");
            let symbol = dm(&data, &options);
            let SymbolKind::Matrix(m) = &symbol.kind else {
                panic!("not a matrix")
            };
            assert_eq!((m.height, m.width), (usize::from(rows), usize::from(cols)));
            let module = [2.0, 2.5, 3.0][(index + k) % 3];
            expect(&symbol, &data, module);
        }
    }
}

#[test]
fn auto_size_and_shapes() {
    let mut rng = Rng::new(11);
    let sizes = datamatrix_sizes();
    for len in [1, 3, 6, 10, 20, 40, 60, 100, 200] {
        let data = rng.string(DIGITS, len);
        for (shape, dmre) in [
            (Shape::Auto, false),
            (Shape::Square, false),
            (Shape::Rectangular, false),
            (Shape::Rectangular, true),
            (Shape::Auto, true),
        ] {
            let options = Options {
                shape,
                dmre,
                ..Options::default()
            };
            let result = encode(Format::DataMatrix, &data, &options);
            if shape == Shape::Rectangular && !dmre && len > 98 {
                assert!(result.is_err());
                continue;
            }
            let symbol = result.unwrap();
            let SymbolKind::Matrix(m) = &symbol.kind else {
                panic!()
            };
            let index = sizes
                .iter()
                .position(|&s| {
                    s == (
                        u8::try_from(m.height).unwrap(),
                        u8::try_from(m.width).unwrap(),
                    )
                })
                .unwrap();
            match shape {
                Shape::Square => assert!(index < 24),
                Shape::Rectangular => assert!(index >= 24),
                Shape::Auto => assert!(dmre || index < 30),
            }
            if !dmre {
                assert!(index < 30);
            }
            expect(&symbol, &data, 2.5);
        }
    }
}

#[test]
fn encodation_modes() {
    let mut rng = Rng::new(12);
    let pools: Vec<(&str, Vec<u8>)> = vec![
        ("digits", rng.string(DIGITS, 400)),
        ("upper", rng.string(UPPER, 400)),
        ("lower", rng.string(LOWER, 400)),
        ("x12", rng.string(X12, 400)),
        ("edifact", rng.string(EDIFACT, 400)),
        ("binary", rng.bytes(400)),
        (
            "ascii",
            (0..400)
                .map(|_| u8::try_from(rng.range(0, 127)).unwrap())
                .collect(),
        ),
        ("printable", printable(&mut rng, 400)),
    ];
    for (name, pool) in &pools {
        for len in [1, 2, 3, 4, 5, 7, 8, 9, 11, 13, 16, 21, 29, 40, 77, 150, 400] {
            let data = &pool[..len];
            let symbol = dm(data, &Options::default());
            expect(&symbol, data, [2.0, 2.5, 3.0, 4.0][len % 4]);
        }
        let _ = name;
    }
}

#[test]
fn mixed_segments() {
    let mut rng = Rng::new(13);
    let alphabets: [&[u8]; 6] = [DIGITS, UPPER, LOWER, X12, EDIFACT, b"\x80\xff\x01\x1f~\x7f"];
    for round in 0..60 {
        let mut data = Vec::new();
        while data.len() < 30 + round * 5 {
            let a = alphabets[rng.range(0, alphabets.len() - 1)];
            let n = rng.range(1, 25);
            data.extend(rng.string(a, n));
        }
        let symbol = dm(&data, &Options::default());
        expect(&symbol, &data, [2.0, 2.5, 3.0][round % 3]);
    }
}

#[test]
fn gs1() {
    // Bracketed input and the data the reader reports (FNC1 as 0x1D).
    let cases: [(&str, &[u8]); 5] = [
        (
            "(01)09501101530003(17)250101(10)ABC123",
            b"01095011015300031725010110ABC123",
        ),
        (
            "(10)LOT42(21)SERIAL7(240)ABCDEF",
            b"10LOT42\x1d21SERIAL7\x1d240ABCDEF",
        ),
        (
            "(01)09501101530003(10)abcdefghijklmnop(21)qrstuvwxyz(15)250101",
            b"010950110153000310abcdefghijklmnop\x1d21qrstuvwxyz\x1d15250101",
        ),
        (
            "[01]09501101530003[3103]000123",
            b"01095011015300033103000123",
        ),
        (
            "(8004)1234567890123456789012345678(8003)01234567890128",
            b"80041234567890123456789012345678\x1d800301234567890128",
        ),
    ];
    for (i, (input, expected)) in cases.iter().enumerate() {
        let options = Options {
            gs1: true,
            ..Options::default()
        };
        let symbol = dm(input.as_bytes(), &options);
        let found = read(&symbol, 3.0);
        assert_eq!(found.len(), 1, "case {i}");
        assert_eq!(found[0].gs1, Some(true), "case {i}");
        let got = found[0]
            .payload_bytes
            .clone()
            .unwrap_or_else(|| found[0].text.as_bytes().to_vec());
        assert_eq!(&got, expected, "case {i}");
    }
}

#[test]
fn eci() {
    let text = "Grüße aus Köln, 5 € – ünïcödé ✓";
    for eci in [26u32, 3] {
        let data: Vec<u8> = if eci == 26 {
            text.as_bytes().to_vec()
        } else {
            b"Gr\xfc\xdfe aus K\xf6ln".to_vec()
        };
        let options = Options {
            eci: Some(eci),
            ..Options::default()
        };
        let symbol = dm(&data, &options);
        expect_eci(&symbol, &data, eci);
    }
}

fn expect_eci(symbol: &Symbol, data: &[u8], eci: u32) {
    let found = read(symbol, 3.0);
    assert_eq!(found.len(), 1, "eci {eci}");
    let b = &found[0];
    if let Some(bytes) = &b.payload_bytes {
        assert_eq!(bytes, data, "eci {eci}");
    }
    if eci == 26 {
        assert_eq!(b.text.as_bytes(), data);
    }
}

#[test]
fn reader_init_and_structured_append() {
    let mut rng = Rng::new(14);
    for len in [1, 5, 30, 90] {
        let data = rng.string(UPPER, len);
        let symbol = dm(
            &data,
            &Options {
                reader_init: true,
                ..Options::default()
            },
        );
        let b = expect(&symbol, &data, 3.0);
        assert_eq!(b.reader_initialization, Some(true));
        assert!(b.structured_append.is_none());
    }
    for (index, count, id) in [
        (1u8, 2u8, 0u16),
        (2, 2, 1),
        (3, 5, 256),
        (16, 16, 64515),
        (1, 16, 12345),
    ] {
        let data = rng.string(LOWER, 25);
        let symbol = dm(
            &data,
            &Options {
                structured_append: Some(StructuredAppend { index, count, id }),
                ..Options::default()
            },
        );
        let b = expect(&symbol, &data, 3.0);
        let sa = b.structured_append.expect("structured append");
        assert_eq!(
            (sa.index, sa.count),
            (usize::from(index), usize::from(count))
        );
        let (id1, id2) = (id / 254 + 1, id % 254 + 1);
        assert_eq!(sa.id.as_deref(), Some(format!("{id1:03}{id2:03}").as_str()));
        assert_ne!(b.reader_initialization, Some(true));
    }
}

#[test]
fn options_are_validated() {
    let bad = |o: Options| encode(Format::DataMatrix, b"1234", &o).is_err();
    assert!(bad(Options {
        rows: Some(200),
        columns: Some(200),
        ..Options::default()
    }));
    assert!(bad(Options {
        structured_append: Some(StructuredAppend {
            index: 3,
            count: 2,
            id: 0,
        }),
        ..Options::default()
    }));
    assert!(bad(Options {
        structured_append: Some(StructuredAppend {
            index: 1,
            count: 2,
            id: 0,
        }),
        reader_init: true,
        ..Options::default()
    }));
    assert!(bad(Options {
        eci: Some(1_000_000),
        ..Options::default()
    }));
    assert!(bad(Options {
        rows: Some(10),
        columns: Some(10),
        shape: Shape::Rectangular,
        ..Options::default()
    }));
    assert!(encode(Format::DataMatrix, &[b'1'; 4000], &Options::default()).is_err());
    assert!(encode(Format::DataMatrix, b"", &Options::default()).is_err());
    assert!(
        encode(
            Format::DataMatrix,
            &[b'1'; 4],
            &Options {
                rows: Some(10),
                columns: Some(10),
                ..Options::default()
            }
        )
        .is_ok()
    );
    assert!(
        encode(
            Format::DataMatrix,
            &[b'1'; 7],
            &Options {
                rows: Some(10),
                columns: Some(10),
                ..Options::default()
            }
        )
        .is_err()
    );
}

// ---------------------------------------------------------------------------
// Zint cross-check

fn zint_matrix(args: &[&str], data: &str) -> Option<Vec<Vec<bool>>> {
    let out = Command::new("zint")
        .args(["-b", "DATAMATRIX", "--dump"])
        .args(args)
        .args(["-d", data])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    // Each row is hex digits (groups of two); every digit is four modules.
    let rows: Vec<Vec<bool>> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            l.chars()
                .filter(char::is_ascii_hexdigit)
                .flat_map(|h| {
                    let v = h.to_digit(16).unwrap();
                    (0..4).map(move |i| v & (8 >> i) != 0)
                })
                .collect()
        })
        .collect();
    // The bottom row is solid dark across the symbol width.
    let width = rows.last()?.iter().take_while(|&&d| d).count();
    Some(rows.into_iter().map(|r| r[..width].to_vec()).collect())
}

fn matrix_of(symbol: &Symbol) -> Vec<Vec<bool>> {
    let SymbolKind::Matrix(m) = &symbol.kind else {
        panic!()
    };
    (0..m.height)
        .map(|y| (0..m.width).map(|x| m.get(x, y)).collect())
        .collect()
}

fn zint_available() -> bool {
    Command::new("zint").arg("--version").output().is_ok()
}

/// Render Zint's matrix and read it with the Tapirscan reader.
fn read_matrix(rows: &[Vec<bool>]) -> Vec<tapirscan::Barcode> {
    let mut m = tapirscan_write::BitMatrix::new(rows[0].len(), rows.len());
    for (y, r) in rows.iter().enumerate() {
        for (x, &d) in r.iter().enumerate() {
            m.set(x, y, d);
        }
    }
    let symbol = Symbol {
        format: Format::DataMatrix,
        kind: SymbolKind::Matrix(m),
        text: String::new(),
        quiet_zone: QuietZone::uniform(2),
        variant: None,
    };
    let image = render::gray(
        &symbol,
        &tapirscan_write::RenderOptions {
            module_size: 3.0,
            ..tapirscan_write::RenderOptions::default()
        },
    );
    read_image(&image, Format::DataMatrix)
}

#[test]
fn zint_identical_for_unambiguous_payloads() {
    if !zint_available() {
        eprintln!("zint not found; skipping");
        return;
    }
    let mut rng = Rng::new(20);
    let sizes = datamatrix_sizes();
    let mut compared = 0;
    // Pure digit payloads of even length have a unique minimal encodation
    // (one codeword per digit pair). Fill every size, forced.
    for (index, &(rows, cols)) in sizes.iter().enumerate() {
        let options = size_options(index, (rows, cols));
        let pool = rng.string(DIGITS, 3300);
        let mut data = fill(&pool, &options);
        data.truncate(data.len() & !1);
        for len in [data.len(), (data.len() / 2) & !1, 2] {
            let text = std::str::from_utf8(&data[..len]).unwrap().to_owned();
            let vers = (index + 1).to_string();
            let vers_arg = format!("--vers={vers}");
            let mut args = vec![vers_arg.as_str()];
            if index >= 30 {
                args.push("--dmre");
            }
            let Some(theirs) = zint_matrix(&args, &text) else {
                panic!("zint failed for size {index} len {len}");
            };
            let ours = dm(text.as_bytes(), &options);
            assert_eq!(theirs.len(), usize::from(rows), "rows size {index}");
            assert_eq!(theirs[0].len(), usize::from(cols), "cols size {index}");
            assert_eq!(matrix_of(&ours), theirs, "size {index} len {len}");
            compared += 1;
        }
    }
    assert!(compared >= 140);
}

#[test]
fn zint_identical_ascii_text() {
    if !zint_available() {
        return;
    }
    // Short ASCII strings where C40 etc. do not pay off.
    for text in ["A", "Hello", "AB1", "a", "1a2b", "Test!", "x\ty"] {
        let ours = dm(text.as_bytes(), &Options::default());
        let theirs = zint_matrix(&[], text).expect("zint");
        let ours = matrix_of(&ours);
        assert_eq!(ours.len(), theirs.len(), "{text}");
        assert_eq!(ours, theirs, "{text}");
    }
}

#[test]
fn zint_options_match_or_both_decode() {
    if !zint_available() {
        return;
    }
    let mut rng = Rng::new(21);
    // Same size and fixed patterns; both matrices decode to the same payload.
    let cases: Vec<(String, Vec<&str>, Options)> = vec![
        (
            "(01)09501101530003(17)250101(10)ABC123".into(),
            vec!["--gs1", "--gs1parens"],
            Options {
                gs1: true,
                ..Options::default()
            },
        ),
        (
            "HELLO WORLD".into(),
            vec!["--init"],
            Options {
                reader_init: true,
                ..Options::default()
            },
        ),
        (
            "structured append test".into(),
            vec!["--structapp=2,5,002003"],
            Options {
                structured_append: Some(StructuredAppend {
                    index: 2,
                    count: 5,
                    id: 256,
                }),
                ..Options::default()
            },
        ),
        (
            "square only 12345678".into(),
            vec!["--square"],
            Options {
                shape: Shape::Square,
                ..Options::default()
            },
        ),
        (
            "123456".into(),
            vec!["--dmre"],
            Options {
                dmre: true,
                ..Options::default()
            },
        ),
    ];
    for (text, args, options) in cases {
        let theirs = zint_matrix(&args, &text).expect("zint");
        let ours = matrix_of(&dm(text.as_bytes(), &options));
        println!(
            "{text:?}: ours {}x{} theirs {}x{}",
            ours[0].len(),
            ours.len(),
            theirs[0].len(),
            theirs.len()
        );
        let found_theirs = read_matrix(&theirs);
        let found_ours = read_matrix(&ours);
        assert_eq!(found_theirs.len(), 1, "zint matrix of {text:?} not read");
        assert_eq!(found_ours.len(), 1, "own matrix of {text:?} not read");
        assert_eq!(found_ours[0].text, found_theirs[0].text, "{text:?}");
        assert_eq!(found_ours[0].gs1, found_theirs[0].gs1, "{text:?}");
        assert_eq!(
            found_ours[0].reader_initialization, found_theirs[0].reader_initialization,
            "{text:?}"
        );
        assert_eq!(
            found_ours[0].structured_append, found_theirs[0].structured_append,
            "{text:?}"
        );
        if ours.len() == theirs.len() && ours[0].len() == theirs[0].len() {
            // Finder and timing patterns are identical for equal sizes.
            let (h, w) = (ours.len(), ours[0].len());
            for y in 0..h {
                assert_eq!(ours[y][0], theirs[y][0]);
            }
            for x in 0..w {
                assert_eq!(ours[h - 1][x], theirs[h - 1][x]);
                assert_eq!(ours[0][x], theirs[0][x]);
            }
        }
    }
    let _ = &mut rng;
}

#[test]
fn zint_size_is_never_smaller_and_both_decode() {
    if !zint_available() {
        return;
    }
    let mut rng = Rng::new(22);
    let alphabets: [&[u8]; 5] = [DIGITS, UPPER, LOWER, X12, EDIFACT];
    let mut worse = Vec::new();
    for round in 0..120 {
        let mut data = Vec::new();
        while data.len() < 8 + round / 2 {
            let a = alphabets[rng.range(0, alphabets.len() - 1)];
            let n = rng.range(1, 20);
            data.extend(rng.string(a, n));
        }
        // Zint takes the data as an argument: keep it printable.
        data.retain(|&b| (32..127).contains(&b));
        let text = String::from_utf8(data).unwrap();
        let ours = matrix_of(&dm(text.as_bytes(), &Options::default()));
        let theirs = zint_matrix(&[], &text).expect("zint");
        let (a, b) = (ours.len() * ours[0].len(), theirs.len() * theirs[0].len());
        if a > b {
            worse.push(format!(
                "{text:?}: ours {}x{} zint {}x{}",
                ours.len(),
                ours[0].len(),
                theirs.len(),
                theirs[0].len()
            ));
        }
        let got = read_matrix(&theirs);
        assert_eq!(got.len(), 1, "zint matrix of {text:?} not read");
        assert_eq!(got[0].text, text);
    }
    assert!(worse.is_empty(), "larger than Zint:\n{}", worse.join("\n"));
}
