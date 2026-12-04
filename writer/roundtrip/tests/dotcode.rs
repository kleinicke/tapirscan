//! `DotCode` symbols compared module by module with Zint 2.16 (`zint` on the
//! path), and rendered symbols read back with the reader.

use tapirscan_write::{Error, Format, Options, StructuredAppend, SymbolKind, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, temp_file, zint_for, zint_path};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const PUNCT: &[u8] = b" .,:/-+*#%&()!?;'\"<>=@[]_{}|~\\^`$";

/// Case-count multiplier: set `DOTCODE_SCALE=20` for a long soak run.
fn scale() -> usize {
    std::env::var("DOTCODE_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

/// `lo..=hi` characters from `alphabet`.
fn run(rng: &mut Rng, alphabet: &[u8], lo: usize, hi: usize) -> Vec<u8> {
    let n = rng.range(lo, hi);
    rng.string(alphabet, n)
}

/// A random payload of one of several shapes that drive the Annex F mode
/// switches: digits, text, control characters, CR LF, binary runs, 17..10 date
/// patterns and macro headers.
fn payload(rng: &mut Rng, kind: usize, len: usize) -> Vec<u8> {
    match kind % 12 {
        0 => rng.string(DIGITS, len),
        1 => rng.string(UPPER, len),
        2 => {
            let mut all = UPPER.to_vec();
            all.extend_from_slice(LOWER);
            all.extend_from_slice(DIGITS);
            all.extend_from_slice(PUNCT);
            rng.string(&all, len)
        }
        3 => rng.bytes(len),
        4 => {
            // Text, digit runs of varying length, punctuation.
            let mut d = rng.string(LOWER, len / 4 + 1);
            d.extend(rng.string(DIGITS, len / 2 + 5));
            d.extend(rng.string(PUNCT, len / 4 + 1));
            d
        }
        5 => rng.string(b"\x09\x1c\x1d\x1e\x1f\x01\x00\x7f\r\nAB12", len),
        6 => {
            // Digits around bytes above 127: binary shifts and latches.
            let mut d = Vec::new();
            for _ in 0..=len / 3 {
                d.extend(run(rng, DIGITS, 0, 6));
                d.extend(run(rng, b"\x80\xa0\xe9\xff\x9f", 1, 3));
                d.extend(run(rng, UPPER, 0, 3));
            }
            d
        }
        7 => {
            // 17yymmdd10... patterns in numeric runs.
            let mut d = Vec::new();
            for _ in 0..=len / 12 {
                d.extend_from_slice(b"17");
                d.extend(rng.string(DIGITS, 6));
                d.extend_from_slice(b"10");
                d.extend(run(rng, DIGITS, 0, 9));
                d.extend(run(rng, UPPER, 0, 2));
            }
            d
        }
        8 => {
            // Macro headers: [)> RS 05/06/12 GS ... RS EOT, or other formats.
            let fmt = [&b"05"[..], b"06", b"12", b"07", b"99", b"0x"][rng.range(0, 5)];
            let mut d = b"[)>\x1e".to_vec();
            d.extend_from_slice(fmt);
            if rng.range(0, 3) > 0 {
                d.push(0x1d);
            }
            d.extend(rng.string(b"ABCDEF0123456789 -/", len));
            match rng.range(0, 3) {
                0 => d.extend_from_slice(b"\x1e\x04"),
                1 => d.push(0x04),
                _ => {}
            }
            d
        }
        9 => {
            // Control characters first (macro avoidance), then text.
            let mut d = rng.string(b"\x09\x1c\x1d\x1e", 1);
            d.extend(rng.string(UPPER, len));
            d
        }
        10 => {
            // Numeric start that triggers FNC1 versus not.
            let mut d = run(rng, DIGITS, 1, 4);
            d.extend(rng.string(UPPER, len / 2));
            d.extend(rng.string(DIGITS, len / 2));
            d
        }
        _ => {
            // Lower-case and control mix: sets A and B shifts.
            let mut d = Vec::new();
            for _ in 0..=len / 4 {
                d.extend(run(rng, LOWER, 1, 5));
                d.extend(run(rng, b"\x01\x02\x1f\x00\x7f", 1, 3));
            }
            d
        }
    }
}

/// A random GS1 element string in the `(AI)value` form.
fn gs1_payload(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    let mut alnum = UPPER.to_vec();
    alnum.extend_from_slice(DIGITS);
    for _ in 0..rng.range(1, 5) {
        match rng.range(0, 7) {
            0 => {
                out.extend_from_slice(b"(01)");
                out.extend(rng.string(DIGITS, 14));
            }
            1 => {
                out.extend_from_slice(b"(17)");
                out.extend(rng.string(DIGITS, 6));
            }
            2 => {
                out.extend_from_slice(b"(10)");
                out.extend(run(rng, &alnum, 1, 20));
            }
            3 => {
                out.extend_from_slice(b"(21)");
                out.extend(run(rng, &alnum, 1, 20));
            }
            4 => {
                out.extend_from_slice(b"(11)");
                out.extend(rng.string(DIGITS, 6));
            }
            5 => {
                out.extend_from_slice(b"(37)");
                out.extend(run(rng, DIGITS, 1, 8));
            }
            6 => {
                out.extend_from_slice(b"(240)");
                out.extend(run(rng, &alnum, 1, 30));
            }
            _ => {
                out.extend_from_slice(b"(30)");
                out.extend(run(rng, DIGITS, 1, 8));
            }
        }
    }
    out
}

/// Zint's `--dump` rows (a trailing partial byte of up to four modules is one
/// hex digit), or `None` when Zint refuses the input.
fn zint(args: &[String], data: &[u8], gs1: bool) -> Option<Vec<Vec<bool>>> {
    let file = temp_file("dotcode");
    std::fs::write(&file, data).ok()?;
    let mut cmd = std::process::Command::new(zint_path().expect("zint"));
    cmd.args(["-b", "DOTCODE", "--dump"]);
    if gs1 {
        cmd.args(["--gs1", "--gs1parens", "--gs1nocheck"]);
    } else {
        cmd.arg("--binary");
    }
    let out = cmd.arg("-i").arg(&file).args(args).output();
    let _ = std::fs::remove_file(&file);
    let out = out.expect("zint runs");
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.code().is_some() && message.contains("Error"),
            "zint failed ({}): {message}",
            out.status
        );
        return None;
    }
    let text = String::from_utf8(out.stdout).expect("zint dump");
    assert!(!text.trim().is_empty(), "zint printed no symbol");
    let rows: Vec<Vec<bool>> = text
        .lines()
        .filter(|l| !l.starts_with("Warning"))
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
    Some(rows)
}

fn zint_args(o: &Options) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(v) = o.columns {
        a.push(format!("--vers={v}"));
    }
    if let Some(m) = o.mask {
        a.push(format!("--mask={m}"));
    }
    if let Some(e) = o.eci {
        a.push(format!("--eci={e}"));
    }
    if o.reader_init {
        a.push("--init".into());
    }
    if let Some(StructuredAppend {
        index: i, count: c, ..
    }) = o.structured_append
    {
        a.push(format!("--structapp={i},{c}"));
    }
    a
}

/// Encode with both and compare; returns whether a symbol was produced.
fn compare(data: &[u8], o: &Options) -> bool {
    let ours = encode(Format::DotCode, data, o);
    if zint_path().is_none() {
        return ours.is_ok();
    }
    let theirs = zint(&zint_args(o), data, o.gs1);
    match (ours, theirs) {
        (Ok(sym), Some(rows)) => {
            let SymbolKind::Dots(m) = &sym.kind else {
                panic!("not a dot matrix");
            };
            assert_eq!(m.height, rows.len(), "height: {data:02x?} {o:?}");
            for (y, row) in rows.iter().enumerate() {
                assert!(row.len() >= m.width && row.len() < m.width + 8);
                let mine: Vec<bool> = (0..m.width).map(|x| m.get(x, y)).collect();
                assert_eq!(mine, row[..m.width], "row {y}: {data:02x?} {o:?}");
                assert!(row[m.width..].iter().all(|&b| !b));
            }
            true
        }
        (Err(Error::DataTooLong | Error::InvalidOption(_)), None) => false,
        (ours, theirs) => panic!(
            "disagree on {data:02x?} {o:?}: ours ok={} zint ok={}",
            ours.is_ok(),
            theirs.is_some()
        ),
    }
}

#[test]
fn automatic_sizes_and_masks() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("automatic_sizes_and_masks (Zint comparison)");
    let mut rng = Rng::new(31);
    let mut done = 0;
    for i in 0..260 * scale() {
        let len = match i % 5 {
            0 => rng.range(1, 6),
            1 => rng.range(6, 30),
            2 => rng.range(30, 100),
            3 => rng.range(100, 300),
            _ => rng.range(1, 60),
        };
        let data = payload(&mut rng, i, len);
        if compare(&data, &Options::default()) {
            done += 1;
        }
    }
    assert!(done > 240 * scale(), "{done}");
}

#[test]
fn fixed_columns_and_masks() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("fixed_columns_and_masks (Zint comparison)");
    let mut rng = Rng::new(32);
    let mut done = 0;
    for i in 0..220 * scale() {
        let len = rng.range(1, 80);
        let data = payload(&mut rng, i, len);
        let mut options = Options::default();
        options.columns = if i % 3 == 0 {
            None
        } else {
            Some(u8::try_from(rng.range(5, 60)).unwrap())
        };
        options.mask = if i % 4 == 0 {
            None
        } else {
            Some(u8::try_from(i % 8).unwrap())
        };
        if compare(&data, &options) {
            done += 1;
        }
    }
    assert!(done > 150 * scale(), "{done}");
}

#[test]
fn every_mask_and_wide_columns() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("every_mask_and_wide_columns (Zint comparison)");
    let data = b"Tapirscan DotCode 0123456789 abc \xe9\xff";
    for mask in 0..8u8 {
        let mut options = Options::default();
        options.mask = Some(mask);
        assert!(compare(data, &options));
    }
    for columns in [5u8, 6, 7, 8, 9, 10, 11, 12, 13, 31, 64, 120, 199, 200] {
        let mut options = Options::default();
        options.columns = Some(columns);
        compare(data, &options);
        compare(b"1234567890", &options);
    }
    // Out-of-range options are rejected.
    for bad in [4u8, 201] {
        let mut options = Options::default();
        options.columns = Some(bad);
        assert!(matches!(
            encode(Format::DotCode, b"x", &options),
            Err(Error::InvalidOption(_))
        ));
    }
}

#[test]
fn eci_reader_init_and_structured_append() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("eci_reader_init_and_structured_append (Zint comparison)");
    let mut rng = Rng::new(33);
    let mut done = 0;
    for i in 0..140 * scale() {
        let len = rng.range(1, 50);
        let data = payload(&mut rng, i, len);
        let mut options = Options::default();
        match i % 4 {
            0 => {
                options.eci = Some(
                    [3u32, 26, 20, 39, 40, 899, 900, 16_383, 16_384, 811_799][rng.range(0, 9)],
                );
            }
            1 => options.reader_init = true,
            2 => {
                let count = u8::try_from(rng.range(2, 35)).unwrap();
                let index = u8::try_from(rng.range(1, usize::from(count))).unwrap();
                options.structured_append = Some(StructuredAppend::new(index, count, 0));
            }
            _ => {
                options.eci = Some(u32::try_from(rng.range(3, 900)).unwrap());
                options.reader_init = rng.range(0, 1) == 0;
                options.structured_append = Some(StructuredAppend::new(2, 3, 0));
            }
        }
        if i % 5 == 0 {
            options.columns = Some(u8::try_from(rng.range(10, 40)).unwrap());
        }
        if compare(&data, &options) {
            done += 1;
        }
    }
    assert!(done > 100 * scale(), "{done}");
}

#[test]
fn gs1_payloads() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("gs1_payloads (Zint comparison)");
    let mut rng = Rng::new(34);
    let mut done = 0;
    for i in 0..100 * scale() {
        let data = gs1_payload(&mut rng);
        let mut options = Options::default();
        options.gs1 = true;
        options.reader_init = i % 10 == 0;
        options.columns = (i % 3 == 0).then(|| u8::try_from(rng.range(15, 40)).unwrap());
        options.mask = (i % 4 == 0).then(|| u8::try_from(i % 8).unwrap());
        if compare(&data, &options) {
            done += 1;
        }
    }
    assert!(done > 90 * scale(), "{done}");
}

#[test]
fn long_payloads() {
    // Without Zint, `compare` only encodes.
    let _ = zint_for("long_payloads (Zint comparison)");
    let mut rng = Rng::new(35);
    for kind in 0..12 {
        let data = payload(&mut rng, kind, 400);
        compare(&data, &Options::default());
    }
    // Largest symbols and the overflow edge.
    let digits = rng.string(DIGITS, 1500);
    compare(&digits, &Options::default());
    compare(&rng.bytes(700), &Options::default());
    assert!(matches!(
        encode(Format::DotCode, &rng.bytes(5000), &Options::default()),
        Err(Error::DataTooLong)
    ));
}

#[test]
fn rejects_bad_options() {
    let bad = [
        {
            let mut o = Options::default();
            o.mask = Some(8);
            o
        },
        {
            let mut o = Options::default();
            o.structured_append = Some(StructuredAppend::new(1, 1, 0));
            o
        },
        {
            let mut o = Options::default();
            o.structured_append = Some(StructuredAppend::new(3, 2, 0));
            o
        },
        {
            let mut o = Options::default();
            o.structured_append = Some(StructuredAppend::new(1, 2, 7));
            o
        },
        {
            let mut o = Options::default();
            o.eci = Some(19);
            o
        },
        {
            let mut o = Options::default();
            o.eci = Some(811_800);
            o
        },
    ];
    for o in bad {
        assert!(matches!(
            encode(Format::DotCode, b"abc", &o),
            Err(Error::InvalidOption(_))
        ));
    }
    assert!(encode(Format::DotCode, b"", &Options::default()).is_err());
}

/// The one symbol read from a rendering at `module` pixels per module.
fn read_one(data: &[u8], options: &Options, module: f32) -> Option<tapirscan::Barcode> {
    let symbol = match encode(Format::DotCode, data, options) {
        Ok(symbol) => symbol,
        Err(Error::DataTooLong) => return None,
        Err(e) => panic!("encode {data:02x?} {options:?}: {e}"),
    };
    let mut found = read(&symbol, module);
    assert_eq!(found.len(), 1, "at {module} px: {data:02x?} {options:?}");
    found.pop()
}

fn bytes(found: &tapirscan::Barcode) -> Vec<u8> {
    found
        .payload_bytes
        .clone()
        .unwrap_or_else(|| found.text.clone().into_bytes())
}

#[test]
fn reads_back_random_payloads() {
    let mut rng = Rng::new(36);
    let mut done = 0;
    for i in 0..120 * scale() {
        let len = if i % 20 == 0 {
            rng.range(100, 250)
        } else {
            rng.range(1, 60)
        };
        let data = payload(&mut rng, i, len);
        let mut options = Options::default();
        options.mask = (i % 3 == 0).then(|| u8::try_from(i % 8).unwrap());
        let module = [4., 5., 7.5][i % 3];
        if let Some(found) = read_one(&data, &options, module) {
            assert_eq!(bytes(&found), data, "{options:?} at {module} px");
            done += 1;
        }
    }
    assert!(done > 110 * scale(), "{done}");
}

#[test]
fn reads_back_structured_append_and_reader_init() {
    let mut options = Options::default();
    options.structured_append = Some(StructuredAppend::new(2, 5, 0));
    let found = read_one(b"part two", &options, 5.).expect("fits");
    let append = found.structured_append.as_ref().expect("structured append");
    assert_eq!((append.index, append.count), (2, 5));
    assert_eq!(bytes(&found), b"part two");

    let mut options = Options::default();
    options.reader_init = true;
    let found = read_one(b"setup", &options, 5.).expect("fits");
    assert_eq!(found.reader_initialization, Some(true));
}

#[test]
fn writes_an_implied_macro_trailer_once() {
    // A short macro 05 message that ends in its trailer: the trailer is implied
    // by the macro and must not be encoded a second time.
    let data = [91, 41, 62, 30, 48, 54, 29, 0, 97, 0, 30, 28, 9, 97, 30, 4];
    let found = read_one(&data, &Options::default(), 5.).expect("fits");
    assert_eq!(bytes(&found), data);
}

#[test]
fn reads_a_symbol_with_many_dots_two_modules_apart() {
    // Around some dots of this symbol most neighbours are two modules away,
    // which once split it into the lattices of every second dot.
    let data = b"-loL0Ri3gC1EIjsIm93xX";
    for module in [4., 5., 10.] {
        let found = read_one(data, &Options::default(), module).expect("fits");
        assert_eq!(bytes(&found), data);
    }
}

#[test]
fn reads_the_smallest_symbols() {
    // Few data codewords, which must read without a correction. In "BE" and
    // the like, the printed corners of the mask cover codeword dots.
    let options = Options::default();
    let short = (b' '..=b'~').map(|c| vec![c]);
    let digits = (0..100).map(|n| format!("{n:02}").into_bytes());
    let corners = ["BE", "a4", "3E", "H1", "CC", "8585", "2110"].map(|t| t.as_bytes().to_vec());
    for data in short.chain(digits).chain(corners) {
        for module in [4.0, 5.0, 7.5] {
            let found = read_one(&data, &options, module).expect("fits");
            assert_eq!(bytes(&found), data, "at {module} px");
        }
    }
}
