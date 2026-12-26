//! The symbology identifier of every format, on plain and on GS1 symbols.

use tapirscan::parse_content;
use tapirscan_write::{Format, Options, Variant, encode};
use tapirscan_write_roundtrip::{read, read_formats, reader_format};

/// The only read of `data` as `format`: its text, identifier and content.
fn scan(format: Format, data: &str, options: &Options) -> tapirscan::Barcode {
    let symbol = encode(format, data.as_bytes(), options)
        .unwrap_or_else(|error| panic!("{format} {data}: {error}"));
    let mut reads = read(&symbol, 3.0);
    assert_eq!(reads.len(), 1, "{format} {data}: {reads:?}");
    assert_eq!(reads[0].text, symbol.text, "{format}");
    reads.remove(0)
}

#[test]
fn plain_symbols() {
    let mut seen = Vec::new();
    for (format, data, identifier) in [
        (Format::Ean13, "4006381333931", Some("]E0")),
        (Format::Upca, "036000291452", Some("]E0")),
        (Format::Upce, "01234565", Some("]E0")),
        (Format::Ean8, "96385074", Some("]E4")),
        (Format::Code128, "Tapir-128", Some("]C0")),
        (Format::Code39, "TAPIR-39", Some("]A0")),
        (Format::Code39Extended, "Tapir-39", Some("]A4")),
        (Format::Code93, "TAPIR-93", Some("]G0")),
        (Format::Code11, "123-456", Some("]H1")),
        (Format::Codabar, "A40156B", Some("]F0")),
        (Format::Itf, "123456", Some("]I0")),
        (Format::Itf, "00012345678905", Some("]I1")),
        (Format::Itf, "00012345678906", Some("]I0")),
        (Format::Industrial25, "123456", Some("]S0")),
        (Format::Iata25, "123456", Some("]R0")),
        (Format::Matrix25, "123456", None),
        (Format::Datalogic25, "123456", None),
        (Format::MsiPlessey, "123456", Some("]M0")),
        (Format::Telepen, "Tapir", Some("]B0")),
        (Format::TelepenNumeric, "123456", Some("]B1")),
        (Format::Pharmacode, "1234", None),
        (Format::Code32, "012345676", None),
        (Format::Pzn, "02532876", None),
        (Format::QrCode, "Tapir", Some("]Q1")),
        (Format::MicroQrCode, "TAPIR", Some("]Q1")),
        (Format::RmQrCode, "TAPIR", Some("]Q1")),
        (Format::DataMatrix, "Tapir", Some("]d1")),
        (Format::Aztec, "Tapir", Some("]z0")),
        (Format::HanXin, "Tapir", Some("]h0")),
        (Format::DotCode, "Tapir DotCode", Some("]J0")),
        (Format::MaxiCode, "Tapir", Some("]U0")),
        (Format::Pdf417, "Tapir", Some("]L2")),
        (Format::MicroPdf417, "Tapir", Some("]L2")),
        (Format::Rm4scc, "SN34RD1A", None),
        (Format::Kix, "1231FZ13XHS", None),
        (Format::AustraliaPost, "1196184209", None),
        (Format::JapanPost, "15400233-16-4-205", None),
        (Format::IntelligentMail, "01234567094987654321", None),
        (Format::Mailmark, "1100000000000XY11     ", None),
        (Format::KoreaPost, "123456", None),
        (Format::Postnet, "55555123799", None),
        (Format::Planet, "55555123799", None),
    ] {
        let read = scan(format, data, &Options::default());
        assert_eq!(
            read.symbology_identifier.as_deref(),
            identifier,
            "{format} {data}"
        );
        seen.push(format);
    }
    for format in Format::ALL {
        let elsewhere = [
            Format::DataBar,
            Format::DataBarExpanded,
            Format::DataBarLimited,
            Format::DxFilmEdge,
        ];
        assert!(
            seen.contains(format) || elsewhere.contains(format),
            "{format} is not tested"
        );
    }
}

#[test]
fn symbols_with_options() {
    let mut one = Options::default();
    one.check_digits = Some(1);
    let mut rune = Options::default();
    rune.variant = Some(Variant::Rune);
    let mut address = Options::default();
    address.mode = Some(2);
    address.primary = Some("152382802 840 001".into());
    let mut gs1 = Options::default();
    gs1.gs1 = true;
    for (format, data, options, identifier) in [
        (Format::Code11, "123-456", &one, "]H0"),
        (Format::Aztec, "25", &rune, "]zC"),
        (Format::MaxiCode, "Tapir", &address, "]U1"),
        (Format::DotCode, "12\u{1d}ABC123", &gs1, "]J0"),
    ] {
        let read = scan(format, data, options);
        assert_eq!(read.symbology_identifier.as_deref(), Some(identifier));
        assert!(!read.gs1, "{format}");
    }
}

/// `identifier + text` tells a receiver what the read itself says.
#[test]
fn gs1_symbols() {
    let elements = "(01)09501101530003(10)ABC(21)7";
    let mut gs1 = Options::default();
    gs1.gs1 = true;
    let plain = Options::default();
    for (format, data, options, identifier) in [
        (Format::Code128, elements, &gs1, "]C1"),
        (Format::QrCode, elements, &gs1, "]Q3"),
        (Format::RmQrCode, elements, &gs1, "]Q3"),
        (Format::DataMatrix, elements, &gs1, "]d2"),
        (Format::Aztec, elements, &gs1, "]z1"),
        (Format::DotCode, elements, &gs1, "]J1"),
        (Format::DataBar, "0950110153000", &plain, "]e0"),
        (Format::DataBarLimited, "0950110153000", &plain, "]e0"),
        (Format::DataBarExpanded, elements, &plain, "]e0"),
    ] {
        let read = scan(format, data, options);
        assert_eq!(read.symbology_identifier.as_deref(), Some(identifier));
        let content = read.content();
        assert!(content.is_some(), "{format}: {:?}", read.text);
        let identified = format!("{identifier}{}", read.text);
        assert_eq!(parse_content(&identified, false), content, "{format}");
    }
}

#[test]
fn composite_symbol() {
    let mut options = Options::default();
    options.composite = Some("(10)ABC(21)7".into());
    let symbol = encode(Format::Ean13, b"9501101530003", &options).unwrap();
    let image = tapirscan_write::render::gray(&symbol, &{
        let mut o = tapirscan_write::RenderOptions::default();
        o.module_size = Some(3.0);
        o
    })
    .unwrap();
    let formats = tapirscan::Format::Gs1Composite | reader_format(Format::Ean13);
    let reads = read_formats(&image, formats);
    let read = reads
        .iter()
        .find(|read| read.format == tapirscan::Format::Gs1Composite)
        .unwrap_or_else(|| panic!("{reads:?}"));
    assert_eq!(read.symbology_identifier.as_deref(), Some("]e0"));
    let content = read.content();
    assert!(content.is_some());
    assert_eq!(parse_content(&format!("]e0{}", read.text), false), content);
}
