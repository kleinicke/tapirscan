//! Non-ASCII text reads back unchanged: ECI 26 where the standard has ECIs,
//! ISO 8859-1 in Code 128.

use tapirscan_write::{Error, Format, Options, RenderOptions, encode, encode_str, render};
use tapirscan_write_roundtrip::read_image;

const ECI_FORMATS: [Format; 10] = [
    Format::QrCode,
    Format::RmQrCode,
    Format::DataMatrix,
    Format::Pdf417,
    Format::MicroPdf417,
    Format::Aztec,
    Format::MaxiCode,
    Format::HanXin,
    Format::DotCode,
    // No ECI in the standard; its reader guesses UTF-8.
    Format::MicroQrCode,
];

const TEXTS: [&str; 5] = ["café", "ñ", "€", "日本語", "Zoë €5 日本"];

fn reads_back(format: Format, text: &str) -> Result<(), String> {
    let symbol = match encode_str(format, text, &Options::default()) {
        Ok(symbol) => symbol,
        Err(Error::DataTooLong) if format == Format::MicroQrCode => return Ok(()),
        Err(e) => return Err(format!("{format:?} {text}: {e}")),
    };
    assert_eq!(symbol.text, text, "{format:?}");
    let mut opts = RenderOptions::default();
    opts.module_size = Some(5.0);
    let img = render::gray(&symbol, &opts).expect("renders");
    let reads: Vec<String> = read_image(&img, format)
        .into_iter()
        .map(|b| b.text)
        .collect();
    if reads.iter().any(|r| r == text) {
        Ok(())
    } else {
        Err(format!("{format:?} {text}: read {reads:?}"))
    }
}

#[test]
fn non_ascii_text_reads_back() {
    let misses: Vec<String> = ECI_FORMATS
        .into_iter()
        .flat_map(|f| {
            TEXTS
                .into_iter()
                .filter_map(move |t| reads_back(f, t).err())
        })
        .collect();
    assert!(misses.is_empty(), "{misses:#?}");
}

#[test]
fn code128_latin1_text_reads_back() {
    for text in ["café", "ñ", "Zoë 12345678 Ünïcode ÿ", "\u{80}\u{a0}½"] {
        reads_back(Format::Code128, text).unwrap();
    }
}

#[test]
fn code128_rejects_characters_outside_latin1() {
    for text in ["€", "日本語", "café \u{100}"] {
        let result = encode_str(Format::Code128, text, &Options::default());
        assert!(matches!(result, Err(Error::InvalidData(_))), "{text}");
        // Bytes are written as given.
        assert!(encode(Format::Code128, text.as_bytes(), &Options::default()).is_ok());
    }
}
