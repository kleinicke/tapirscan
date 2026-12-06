use tapirscan_write::augment::{Code, Scene};
use tapirscan_write::{
    BitMatrix, Error, Format, Options, StructuredAppend, Symbol, SymbolKind, encode,
};
use tapirscan_write_roundtrip::{DIGITS, Rng, read, read_formats, reader_format};

const MODULES: [f32; 4] = [2.0, 3.0, 2.5, 4.0];

fn payload_of(found: &tapirscan::Barcode) -> Vec<u8> {
    found
        .payload_bytes
        .clone()
        .unwrap_or_else(|| found.text.as_bytes().to_vec())
}

fn round(format: Format, data: &[u8], options: &Options, module: f32) -> tapirscan::Barcode {
    let symbol =
        encode(format, data, options).unwrap_or_else(|e| panic!("{format} {options:?}: {e}"));
    let mut found = read(&symbol, module);
    assert!(
        !found.is_empty(),
        "{format}: nothing read for {data:?} {options:?} at {module}"
    );
    let barcode = found.remove(0);
    assert_eq!(
        payload_of(&barcode),
        data,
        "{format} {options:?} at {module}: {:?}",
        barcode.text
    );
    barcode
}

fn payloads(rng: &mut Rng) -> Vec<Vec<u8>> {
    let printable: Vec<u8> = (32..127).collect();
    let alnum = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 ";
    let mut all = vec![
        b"A".to_vec(),
        b"PDF417".to_vec(),
        b"1".to_vec(),
        b"0".repeat(50),
        b"Hello, World! 12345678901234567890 end".to_vec(),
        b"\x00\x01\xff".to_vec(),
        b"ab\x80cd".to_vec(),
        b"\r\n\t;<>@[\\]_`~!,:-.$/\"|*()?{}'&#+%*=^ ".to_vec(),
    ];
    for i in 0..30 {
        let n = rng.range(1, 30);
        all.push(match i % 6 {
            0 => rng.string(DIGITS, n * 3),
            1 => rng.string(&printable, n),
            2 => rng.string(alnum, n),
            3 => rng.bytes(n),
            4 => {
                let mut d = rng.string(alnum, 8);
                d.extend(rng.string(DIGITS, 20));
                d.extend(rng.bytes(7));
                d.extend(rng.string(&printable, 10));
                d
            }
            _ => {
                let mut d = rng.string(DIGITS, 30);
                d.extend(rng.string(b"abc", 5));
                d.extend(rng.string(DIGITS, 3));
                d
            }
        });
    }
    all
}

#[test]
fn pdf417_payloads() {
    let mut rng = Rng::new(10);
    for (i, data) in payloads(&mut rng).iter().enumerate() {
        round(Format::Pdf417, data, &Options::default(), MODULES[i % 4]);
    }
}

#[test]
fn pdf417_every_ecc_level() {
    let mut rng = Rng::new(11);
    for ecc in 0..=8u8 {
        for i in 0..3 {
            let n = rng.range(5, 80);
            let data = rng.string(b"Tapirscan 0123456789", n);
            let mut options = Options::default();
            options.ecc = Some(ecc);
            round(
                Format::Pdf417,
                &data,
                &options,
                MODULES[(i + usize::from(ecc)) % 4],
            );
        }
    }
}

#[test]
fn pdf417_columns_and_rows() {
    let mut rng = Rng::new(12);
    for columns in [1u8, 2, 3, 5, 8, 12, 20, 30] {
        let n = rng.range(20, if columns < 3 { 40 } else { 120 });
        let data = rng.string(b"abcdefgh ABC 0123456789", n);
        let mut options = Options::default();
        options.columns = Some(columns);
        round(Format::Pdf417, &data, &options, 2.0);
    }
    for rows in [3u8, 4, 7, 15, 30, 60, 90] {
        let n = rng.range(10, 60);
        let data = rng.string(b"abcdefgh ABC 0123456789", n);
        let mut options = Options::default();
        options.rows = Some(rows);
        let symbol = encode(Format::Pdf417, &data, &options).unwrap();
        let SymbolKind::Matrix(m) = &symbol.kind else {
            panic!()
        };
        assert_eq!(m.height, usize::from(rows) * 3);
        round(Format::Pdf417, &data, &options, 2.0);
    }
    for (columns, rows) in [(2u8, 20u8), (4, 12), (10, 9), (1, 40)] {
        let data = rng.string(b"abcdefgh ABC", 20);
        let mut options = Options::default();
        options.columns = Some(columns);
        options.rows = Some(rows);
        round(Format::Pdf417, &data, &options, 2.5);
    }
}

#[test]
fn pdf417_large() {
    let mut rng = Rng::new(13);
    let numeric = rng.string(DIGITS, 1800);
    round(Format::Pdf417, &numeric, &Options::default(), 2.0);
    let bytes = rng.bytes(900);
    round(Format::Pdf417, &bytes, &Options::default(), 2.0);
    let text = rng.string(b"abcdef ghijkl", 1200);
    round(Format::Pdf417, &text, &Options::default(), 2.0);
}

#[test]
fn pdf417_eci_macro_init() {
    let mut rng = Rng::new(14);
    // The reader decodes only the character sets it knows; larger ECIs are
    // covered by the unit tests of the codeword layout.
    for eci in [0u32, 3, 4, 20, 26, 899] {
        let data = rng.string(b"caf abc 123", 12);
        let mut options = Options::default();
        options.eci = Some(eci);
        round(Format::Pdf417, &data, &options, 2.0);
    }
    for (index, total, id) in [
        (1u8, 3u8, 7u16),
        (2, 3, 7),
        (3, 3, 65535),
        (1, 1, 0),
        (5, 200, 900),
    ] {
        let data = rng.string(b"Macro 0123456789", 25);
        let mut options = Options::default();
        options.structured_append = Some(StructuredAppend::new(index, total, id));
        let found = round(Format::Pdf417, &data, &options, 2.0);
        let sa = found.structured_append.expect("structured append");
        assert_eq!(
            (sa.index, sa.count),
            (usize::from(index), usize::from(total))
        );
        assert!(sa.id.is_some());
    }
    let mut options = Options::default();
    options.reader_init = true;
    let found = round(Format::Pdf417, b"init 42", &options, 2.0);
    assert_eq!(found.reader_initialization, Some(true));
    let mut bad = Options::default();
    bad.structured_append = Some(StructuredAppend::new(3, 2, 0));
    assert!(encode(Format::Pdf417, b"x", &bad).is_err());
    assert!(encode(Format::Pdf417, b"", &Options::default()).is_err());
}

fn micro_sizes() -> Vec<(u8, u8)> {
    let rows: [&[u8]; 4] = [
        &[11, 14, 17, 20, 24, 28],
        &[8, 11, 14, 17, 20, 23, 26],
        &[6, 8, 10, 12, 15, 20, 26, 32, 38, 44],
        &[4, 6, 8, 10, 12, 15, 20, 26, 32, 38, 44],
    ];
    let mut out = Vec::new();
    for (c, list) in rows.iter().enumerate() {
        for &r in *list {
            out.push((u8::try_from(c + 1).unwrap(), r));
        }
    }
    out
}

/// The largest payload of the requested kind that fits the forced size.
fn fill(rng: &mut Rng, cols: u8, rows: u8, options: &Options, kind: usize) -> Vec<u8> {
    let mut len = usize::from(cols) * usize::from(rows) * 2;
    loop {
        let data = match kind {
            0 => rng.string(DIGITS, len),
            1 => rng.string(b"ABCDEFGH abcdefgh 0123", len),
            _ => rng.bytes(len),
        };
        match encode(Format::MicroPdf417, &data, options) {
            Ok(_) => return data,
            Err(Error::DataTooLong) if len > 1 => len = len * 9 / 10,
            Err(e) => panic!("{e}"),
        }
    }
}

#[test]
fn micro_every_size() {
    let mut rng = Rng::new(20);
    for (i, (columns, rows)) in micro_sizes().into_iter().enumerate() {
        for kind in 0..3 {
            let mut options = Options::default();
            options.columns = Some(columns);
            options.rows = Some(rows);
            let data = fill(&mut rng, columns, rows, &options, kind);
            round(
                Format::MicroPdf417,
                &data,
                &options,
                MODULES[(i + kind) % 4],
            );
        }
    }
}

#[test]
fn micro_payloads() {
    let mut rng = Rng::new(21);
    for (i, data) in payloads(&mut rng).iter().enumerate() {
        match encode(Format::MicroPdf417, data, &Options::default()) {
            Ok(_) => {
                round(
                    Format::MicroPdf417,
                    data,
                    &Options::default(),
                    MODULES[i % 4],
                );
            }
            Err(Error::DataTooLong) => {}
            Err(e) => panic!("{e}"),
        }
    }
    for columns in 1..=4u8 {
        let mut options = Options::default();
        options.columns = Some(columns);
        options.eci = Some(26);
        round(Format::MicroPdf417, b"eci 123", &options, 3.0);
    }
}

/// The symbol with its rows `to` modules high instead of two.
fn row_height(mut symbol: Symbol, to: usize) -> Symbol {
    let SymbolKind::Matrix(matrix) = &symbol.kind else {
        panic!("not a matrix");
    };
    let rows = matrix.height / 2;
    let mut out = BitMatrix::new(matrix.width, rows * to);
    for row in 0..rows {
        for y in 0..to {
            for x in 0..matrix.width {
                out.set(x, row * to + y, matrix.get(x, row * 2));
            }
        }
    }
    symbol.kind = SymbolKind::Matrix(out);
    symbol
}

/// Perspective changes the module width along a row: by a half and more at
/// these angles on a symbol this close to the camera.
#[test]
fn micro_in_perspective() {
    let mut rng = Rng::new(22);
    // Yaw, pitch and in-plane rotation in degrees, row height in modules.
    let views = [
        (35.0, 0.0, 0.0, 2),
        (-35.0, 0.0, 0.0, 2),
        (50.0, 0.0, 0.0, 2),
        (-50.0, 0.0, 0.0, 2),
        (45.0, 0.0, 30.0, 2),
        (35.0, 20.0, 0.0, 3),
        (30.0, 25.0, 60.0, 3),
    ];
    let mut failed = Vec::new();
    for columns in 1..=4u8 {
        let data = rng.string(b"ABCDEFGHJKLMNPRSTUVWXYZ0123456789", 14);
        let mut options = Options::default();
        options.columns = Some(columns);
        let symbol = encode(Format::MicroPdf417, &data, &options).expect("encode");
        for (yaw, pitch, rotate, height) in views {
            let sample = Scene::new(900, 900)
                .add(
                    Code::new(row_height(symbol.clone(), height))
                        .at(450.0, 450.0)
                        .module_px(3.0)
                        .tilt(yaw, pitch)
                        .rotate(rotate),
                )
                .render()
                .expect("render");
            let found = read_formats(&sample.image, reader_format(Format::MicroPdf417).into());
            if found.len() != 1 || payload_of(&found[0]) != data {
                failed.push((columns, yaw, pitch, rotate));
            }
        }
    }
    assert!(failed.is_empty(), "not read: {failed:?}");
}
