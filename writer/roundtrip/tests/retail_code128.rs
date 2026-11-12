use tapirscan_write::{Format, Options, encode};
use tapirscan_write_roundtrip::{DIGITS, Rng, read};

fn check(format: Format, data: &[u8], options: &Options, module: f32) -> Vec<tapirscan::Barcode> {
    let symbol = encode(format, data, options).unwrap_or_else(|e| panic!("{format} {data:?}: {e}"));
    let found = read(&symbol, module);
    assert!(
        !found.is_empty(),
        "{format}: nothing read for {:?} at {module} px",
        String::from_utf8_lossy(data)
    );
    found
}

/// Makes a random 7-digit UPC-E body follow the zero-suppression rules.
fn valid_upce(data: &mut [u8]) {
    match data[6] {
        b'3' => data[3] = b'3' + (data[3] - b'0') % 7,
        b'4' => data[4] = b'1' + (data[4] - b'0') % 9,
        b'5'..=b'9' => data[5] = b'1' + (data[5] - b'0') % 9,
        _ => {}
    }
}

#[test]
fn retail() {
    let mut rng = Rng::new(1);
    for i in 0..40 {
        for (format, len) in [
            (Format::Ean13, 12),
            (Format::Upca, 11),
            (Format::Ean8, 7),
            (Format::Upce, 7),
        ] {
            let mut data = rng.string(DIGITS, len);
            if format == Format::Upce {
                data[0] = b'0' + u8::from(i % 2 == 1);
                valid_upce(&mut data);
            }
            let symbol = encode(format, &data, &Options::default()).expect("encode");
            let module = [1.5, 2.0, 3.0, 2.5][i % 4];
            let found = read(&symbol, module);
            assert_eq!(found.len(), 1, "{format} {}", symbol.text);
            assert_eq!(found[0].text, symbol.text, "{format}");
        }
    }
}

#[test]
fn retail_add_ons() {
    let mut rng = Rng::new(2);
    for i in 0..20 {
        let add_on = String::from_utf8(rng.string(DIGITS, if i % 2 == 0 { 2 } else { 5 })).unwrap();
        for format in [Format::Ean13, Format::Upca, Format::Upce, Format::Ean8] {
            let len = match format {
                Format::Ean13 => 12,
                Format::Upca => 11,
                _ => 7,
            };
            let mut data = rng.string(DIGITS, len);
            if format == Format::Upce {
                data[0] = b'0';
                valid_upce(&mut data);
            }
            let options = Options {
                add_on: Some(add_on.clone()),
                ..Options::default()
            };
            let symbol = encode(format, &data, &options).expect("encode");
            let found = check(format, &data, &options, 2.0);
            assert_eq!(
                found[0].ean_add_on.as_deref(),
                Some(add_on.as_str()),
                "{format} {}",
                symbol.text
            );
        }
    }
}

#[test]
fn code128() {
    let mut rng = Rng::new(3);
    let ascii: Vec<u8> = (32..127).collect();
    for i in 0..60 {
        let n = rng.range(1, 30);
        let data = match i % 4 {
            0 => rng.string(DIGITS, n),
            1 => rng.string(&ascii, n),
            2 => {
                let mut d = rng.string(&ascii, 3);
                d.extend(rng.string(DIGITS, 8));
                d.push(b'\t');
                d
            }
            _ => (0..rng.range(1, 12))
                .map(|_| u8::try_from(rng.range(0, 255)).unwrap())
                .collect(),
        };
        let found = check(Format::Code128, &data, &Options::default(), 2.0);
        let got = found[0].payload_bytes.clone().unwrap_or_else(|| {
            found[0]
                .text
                .chars()
                .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                .collect()
        });
        assert_eq!(got, data, "{:?}", found[0].text);
    }
}

#[test]
fn gs1_128() {
    let options = Options {
        gs1: true,
        ..Options::default()
    };
    let found = check(
        Format::Code128,
        b"(01)09501101530003(10)AB12(17)250101",
        &options,
        2.0,
    );
    println!("{:?} {:?}", found[0].text, found[0].gs1);
    assert!(found[0].gs1.is_some() || found[0].text.contains("0109501101530003"));
}
