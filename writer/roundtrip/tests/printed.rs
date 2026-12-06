//! Symbols drawn with their human-readable text and extended guard bars read
//! exactly as the bare bars do.

use tapirscan_write::augment::{Code, Loose, RandomScene, Scene};
use tapirscan_write::{Format, Options, RenderOptions, Symbol, Variant, encode, render};
use tapirscan_write_roundtrip::{read_formats, read_image, reader_format};

fn with(set: impl FnOnce(&mut Options)) -> Options {
    let mut o = Options::default();
    set(&mut o);
    o
}

fn add_on(digits: &str) -> Options {
    with(|o| o.add_on = Some(digits.into()))
}

fn variant(v: Variant) -> Options {
    with(|o| o.variant = Some(v))
}

/// Every format that is not a matrix code and that the reader reads, plus
/// the variations whose drawing differs.
fn cases() -> Vec<(Format, &'static str, Options)> {
    use Format as F;
    let none = Options::default;
    vec![
        (F::Ean13, "400638133393", none()),
        (F::Ean13, "400638133393", add_on("12")),
        (F::Ean13, "978316148410", add_on("52495")),
        (F::Upca, "03600029145", none()),
        (F::Upca, "03600029145", add_on("12345")),
        (F::Ean8, "9638507", none()),
        (F::Ean8, "9638507", add_on("05")),
        (F::Upce, "0123456", none()),
        (F::Upce, "0123456", add_on("52495")),
        (F::Code128, "Tapir-42/x", none()),
        (
            F::Code128,
            "(01)09501101530003(10)AB12",
            with(|o| o.gs1 = true),
        ),
        (F::Code39, "TAPIR-42", none()),
        (F::Code39Extended, "Tapir-42", none()),
        (F::Code32, "012345676", none()),
        (F::Pzn, "02532876", none()),
        (F::Code93, "TAPIR93", none()),
        (F::Itf, "12345678", none()),
        (F::Itf, "1234567890123", variant(Variant::Itf14)),
        (
            F::Itf,
            "1234567890123",
            with(|o| {
                o.variant = Some(Variant::Itf14);
                o.bearer = Some(0);
            }),
        ),
        (F::Codabar, "A123456B", none()),
        (F::Code11, "123-456", none()),
        (F::MsiPlessey, "1234567", none()),
        (F::Industrial25, "1234567", none()),
        (F::Iata25, "1234567", none()),
        (F::Matrix25, "1234567", none()),
        (F::Datalogic25, "1234567", none()),
        (F::Pharmacode, "1234", none()),
        (F::Telepen, "Tapir", none()),
        (F::TelepenNumeric, "123456", none()),
        (F::DataBar, "0950110153000", none()),
        (F::DataBar, "0950110153000", variant(Variant::Stacked)),
        (F::DataBarLimited, "0950110153000", none()),
        (F::DataBarExpanded, "(01)09501101530003(10)AB12", none()),
        (F::Rm4scc, "SN34RD1A", none()),
        (F::Kix, "1231FZ13XHS", none()),
        (F::AustraliaPost, "1196184209", none()),
        (F::JapanPost, "15400233-16-4-205", none()),
        (F::IntelligentMail, "01234567094987654321", none()),
        (F::Mailmark, "1100000000000XY11     ", none()),
        (F::KoreaPost, "123456", none()),
        (F::Postnet, "55555123799", none()),
        (F::Planet, "55555123799", none()),
    ]
}

fn drawn(human_readable: bool, module_size: f32) -> RenderOptions {
    let mut o = RenderOptions::default();
    o.module_size = Some(module_size);
    o.human_readable = human_readable;
    o.asterisks = human_readable;
    o
}

/// Text and add-on of the only symbol in `image`.
fn only(image: &tapirscan_write::Image, symbol: &Symbol, what: &str) -> (String, Option<String>) {
    let found = read_image(image, symbol.format);
    assert_eq!(found.len(), 1, "{what}: {found:?}");
    (found[0].text.clone(), found[0].ean_add_on.clone())
}

#[test]
fn every_format_reads_with_text_and_guard_bars() {
    let mut failures = Vec::new();
    for (format, data, options) in cases() {
        let symbol = encode(format, data.as_bytes(), &options)
            .unwrap_or_else(|e| panic!("{format} {data:?}: {e}"));
        assert!(!symbol.printed.is_empty(), "{format}");
        for module_size in [2.0, 3.0, 2.5] {
            let what = format!("{format} {data:?} at {module_size} px");
            let bare = render::gray(&symbol, &drawn(false, module_size)).expect("renders");
            let printed = render::gray(&symbol, &drawn(true, module_size)).expect("renders");
            assert!(printed.height >= bare.height && printed.data != bare.data);
            let expected = only(&bare, &symbol, &what);
            let found = read_image(&printed, format);
            let same = found.len() == 1
                && (found[0].text.clone(), found[0].ean_add_on.clone()) == expected;
            if !same {
                failures.push(format!("{what}: {expected:?} became {found:?}"));
            }
        }
        if let Some(add_on) = &options.add_on {
            let image = render::gray(&symbol, &drawn(true, 3.0)).expect("renders");
            assert_eq!(only(&image, &symbol, data).1.as_ref(), Some(add_on));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn turned_symbols_read_with_text() {
    for (format, data, options) in cases().into_iter().take(10) {
        let symbol = encode(format, data.as_bytes(), &options).expect("encode");
        for angle in [90.0, 180.0, 17.0] {
            let mut o = drawn(true, 3.0);
            o.rotation = angle;
            let found = read_image(&render::gray(&symbol, &o).expect("renders"), format);
            assert_eq!(found.len(), 1, "{format} {data} at {angle}: {found:?}");
            assert_eq!(found[0].text, symbol.text, "{format} {data} at {angle}");
        }
    }
}

#[test]
fn scenes_read_with_text() {
    let symbols: Vec<_> = [
        (Format::Ean13, "400638133393", Options::default()),
        (Format::Upca, "03600029145", add_on("12")),
        (Format::Code128, "Tapir-42/x", Options::default()),
        (Format::Itf, "1234567890123", variant(Variant::Itf14)),
    ]
    .into_iter()
    .map(|(f, d, o)| encode(f, d.as_bytes(), &o).expect("encode"))
    .collect();
    let (mut read, mut total) = (0, 0);
    for seed in 0..8u64 {
        let mut scene = RandomScene::new(Scene::new(1600, 1200).seed(seed));
        for s in &symbols {
            let mut loose = Loose::new(
                Code::new(s.clone(), 0.0, 0.0)
                    .module_px(3.0)
                    .human_readable(),
            );
            loose.random = 0.2;
            scene = scene.add(loose);
        }
        let sample = scene.render().expect("render");
        let formats = symbols
            .iter()
            .map(|s| tapirscan::Formats::from(reader_format(s.format)))
            .reduce(|a, b| a | b)
            .expect("formats");
        let found = read_formats(&sample.image, formats);
        for t in &sample.codes {
            assert_ne!(t.printed, "");
            total += 1;
            read += usize::from(
                found
                    .iter()
                    .any(|b| b.format == reader_format(t.format) && b.text == t.text),
            );
        }
        for b in &found {
            assert!(
                sample.codes.iter().any(|t| t.text == b.text),
                "seed {seed}: unexpected {b:?}"
            );
        }
    }
    assert!(read * 10 >= total * 9, "{read}/{total}");
}
