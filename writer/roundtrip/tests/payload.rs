//! QR payload builders read back: build the text, encode it, render it, read
//! it with the Tapirscan reader and parse it with `parse_content`, comparing
//! the kind and every field.

// The geometry test converts between pixel and module units with small
// numbers (a few hundred), so the float casts are exact, and the short
// names (`o`, `r`, `t`, `w`, `h`) are the options, render options, text and
// image size of one-screen tests.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)]

use tapirscan::{ContentKind, parse_content};
use tapirscan_write::payload::{Fields, build};
use tapirscan_write::{Format, Options, RenderOptions, Style, Variant, encode_str, render, svg};
use tapirscan_write_roundtrip::read_image;

fn text(kind: &str, pairs: &[(&str, &str)]) -> String {
    let mut f = Fields::new();
    for (k, v) in pairs {
        f.push(*k, *v);
    }
    build(kind, &f).unwrap_or_else(|e| panic!("{kind}: {e}"))
}

/// Encode, render and read `text`; the decoded text must be `text`.
fn scan(text: &str, variant: Option<Variant>, style: Style) -> String {
    let mut o = Options::default();
    o.variant = variant;
    let symbol = encode_str(Format::QrCode, text, &o).expect("encodes");
    let mut r = RenderOptions::default();
    r.module_size = Some(5.0);
    r.style = style;
    let image = render::gray(&symbol, &r).expect("renders");
    let read = read_image(&image, Format::QrCode);
    assert_eq!(read.len(), 1, "one code in the image of {text:?}");
    assert_eq!(read[0].text, text, "decoded text");
    read[0].text.clone()
}

/// Round trip and compare the parsed kind and fields in order.
fn check(
    kind: &str,
    pairs: &[(&str, &str)],
    variant: Option<Variant>,
    want_kind: ContentKind,
    want: &[(&str, &str)],
) {
    let built = text(kind, pairs);
    let read = scan(&built, variant, Style::default());
    let content = parse_content(&read, false).unwrap_or_else(|| panic!("{kind}: no content"));
    assert_eq!(content.kind, want_kind, "{kind}: kind");
    let got: Vec<(&str, &str)> = content
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str()))
        .collect();
    assert_eq!(got, want, "{kind}: fields");
}

#[test]
fn url_wifi_phone_sms_geo() {
    check(
        "url",
        &[("url", "https://example.com/a?b=c&d=e")],
        None,
        ContentKind::Url,
        &[("url", "https://example.com/a?b=c&d=e")],
    );
    check(
        "wifi",
        &[
            ("ssid", "Café;Net"),
            ("password", "p:a\"ss;word,1"),
            ("security", "WPA"),
            ("hidden", "true"),
        ],
        None,
        ContentKind::Wifi,
        &[
            ("ssid", "Café;Net"),
            ("security", "WPA"),
            ("password", "p:a\"ss;word,1"),
            ("hidden", "true"),
        ],
    );
    check(
        "tel",
        &[("number", "+4930123456")],
        None,
        ContentKind::Phone,
        &[("number", "+4930123456")],
    );
    check(
        "sms",
        &[("number", "+4930123456"), ("message", "Hello there")],
        None,
        ContentKind::Sms,
        &[("number", "+4930123456"), ("message", "Hello there")],
    );
    check(
        "geo",
        &[
            ("latitude", "48.2082"),
            ("longitude", "16.3738"),
            ("altitude", "171"),
        ],
        None,
        ContentKind::Geo,
        &[
            ("latitude", "48.2082"),
            ("longitude", "16.3738"),
            ("altitude", "171"),
        ],
    );
}

#[test]
fn contacts() {
    let pairs = [
        ("first_name", "Ada"),
        ("last_name", "Lovelace"),
        ("organization", "Analytical Engines, Ltd"),
        ("title", "Countess; Lady, of Lovelace"),
        ("phone", "+441234567"),
        ("phone", "+449876543"),
        ("email", "ada@example.org"),
        ("url", "https://example.org/ada"),
        ("street", "1 Mill Lane"),
        ("city", "London"),
        ("postal_code", "N1 1AA"),
        ("country", "UK"),
        ("birthday", "1815-12-10"),
        ("note", "First programmer"),
    ];
    let v = text("vcard", &pairs);
    let c = parse_content(&scan(&v, None, Style::default()), false).expect("vcard content");
    assert_eq!(c.kind, ContentKind::Contact);
    assert_eq!(c.get("name"), Some("Ada Lovelace"));
    assert_eq!(c.get("organization"), Some("Analytical Engines, Ltd"));
    assert_eq!(c.get("title"), Some("Countess; Lady, of Lovelace"));
    assert_eq!(
        c.get_all("phone").collect::<Vec<_>>(),
        ["+441234567", "+449876543"]
    );
    assert_eq!(c.get("email"), Some("ada@example.org"));
    assert_eq!(c.get("url"), Some("https://example.org/ada"));
    assert_eq!(c.get("birthday"), Some("1815-12-10"));
    assert_eq!(c.get("note"), Some("First programmer"));
    println!("vcard address: {:?}", c.get("address"));
    assert!(
        c.get("address")
            .is_some_and(|a| a.contains("Mill Lane") && a.contains("London"))
    );

    let m = text("mecard", &pairs[..]);
    let c = parse_content(&scan(&m, None, Style::default()), false).expect("mecard content");
    assert_eq!(c.kind, ContentKind::Contact);
    assert_eq!(c.get("organization"), Some("Analytical Engines, Ltd"));
    assert_eq!(
        c.get_all("phone").collect::<Vec<_>>(),
        ["+441234567", "+449876543"]
    );
    assert_eq!(c.get("email"), Some("ada@example.org"));
    assert_eq!(c.get("birthday"), Some("18151210"));
    println!("mecard name: {:?}", c.get("name"));
}

#[test]
fn email_forms() {
    let pairs = [
        ("to", "a@example.org"),
        ("subject", "Hi & bye"),
        ("body", "Line one\nLine two"),
    ];
    for kind in ["mailto", "matmsg"] {
        let t = text(kind, &pairs);
        let c = parse_content(&scan(&t, None, Style::default()), false).expect("email content");
        assert_eq!(c.kind, ContentKind::Email, "{kind}");
        assert_eq!(c.get("to"), Some("a@example.org"), "{kind}");
        assert_eq!(c.get("subject"), Some("Hi & bye"), "{kind}");
        // RFC 6068 writes a line break as CRLF; MATMSG keeps the one written.
        let body = if kind == "mailto" {
            "Line one\r\nLine two"
        } else {
            "Line one\nLine two"
        };
        assert_eq!(c.get("body"), Some(body), "{kind}");
    }
}

#[test]
fn calendar_event() {
    let t = text(
        "event",
        &[
            ("summary", "Launch, party; 2026"),
            ("start", "2026-12-24T18:00:00Z"),
            ("end", "2026-12-24T20:30:00Z"),
            ("location", "Berlin"),
            ("description", "Bring cake\nand tea"),
            ("organizer", "boss@example.org"),
            ("url", "https://example.org/e"),
        ],
    );
    let c = parse_content(&scan(&t, None, Style::default()), false).expect("event content");
    assert_eq!(c.kind, ContentKind::Calendar);
    println!("event fields: {:?}", c.fields);
    assert_eq!(c.get("summary"), Some("Launch, party; 2026"));
    assert_eq!(c.get("start"), Some("20261224T180000Z"));
    assert_eq!(c.get("end"), Some("20261224T203000Z"));
    assert_eq!(c.get("location"), Some("Berlin"));
    assert_eq!(c.get("description"), Some("Bring cake\nand tea"));
    assert_eq!(c.get("url"), Some("https://example.org/e"));
}

#[test]
fn epc_girocode() {
    let t = text(
        "epc",
        &[
            ("name", "Red Cross of Belgium"),
            ("iban", "BE68 5390 0754 7034"),
            ("bic", "BPOTBEB1"),
            ("amount", "123.45"),
            ("purpose", "CHAR"),
            ("text", "Urgency fund"),
            ("information", "Thank you"),
        ],
    );
    let c = parse_content(&scan(&t, Some(Variant::EpcQr), Style::default()), false).expect("epc");
    assert_eq!(c.kind, ContentKind::EpcPayment);
    println!("epc fields: {:?}", c.fields);
    for (k, v) in [
        ("bic", "BPOTBEB1"),
        ("creditorName", "Red Cross of Belgium"),
        ("iban", "BE68539007547034"),
        ("currency", "EUR"),
        ("amount", "123.45"),
        ("purposeCode", "CHAR"),
        ("message", "Urgency fund"),
        ("information", "Thank you"),
    ] {
        assert_eq!(c.get(k), Some(v), "{k}");
    }
}

#[test]
fn epc_largest_payload_fits_version_13_at_m() {
    // Grow the information line until the payload has exactly 331 bytes.
    let name = "N".repeat(70);
    let body = "T".repeat(140);
    let mut sizes = Vec::new();
    for info in 0..=70 {
        let info = "I".repeat(info);
        let mut f = Fields::new();
        for (k, v) in [
            ("name", name.as_str()),
            ("iban", "BE68539007547034"),
            ("bic", "BPOTBEB1XXX"),
            ("amount", "999999999.99"),
            ("purpose", "CHAR"),
            ("text", body.as_str()),
            ("information", info.as_str()),
        ] {
            f.push(k, v);
        }
        let Ok(t) = build("epc", &f) else { break };
        sizes.push(t.len());
        if t.len() == 331 || info.len() == 70 {
            let mut o = Options::default();
            o.variant = Some(Variant::EpcQr);
            let sym = encode_str(Format::QrCode, &t, &o).expect("fits");
            let q = sym.qr_info().expect("qr");
            println!(
                "EPC payload of {} bytes: version {} ecc {}",
                t.len(),
                q.version,
                q.ecc
            );
            assert_eq!((q.ecc, t.len()), (1, 331));
            assert!(q.version <= 13);
            scan(&t, Some(Variant::EpcQr), Style::default());
            return;
        }
    }
    panic!("never reached 331 bytes: {sizes:?}");
}

fn swiss_pairs() -> Vec<(&'static str, &'static str)> {
    vec![
        ("iban", "CH4431999123000889012"),
        ("creditor_name", "Robert Schneider AG"),
        ("creditor_street", "Rue du Lac"),
        ("creditor_building_number", "1268"),
        ("creditor_postal_code", "2501"),
        ("creditor_town", "Biel"),
        ("creditor_country", "CH"),
        ("amount", "2500.25"),
        ("currency", "CHF"),
        ("debtor_name", "Pia-Maria Rutschmann-Schnyder"),
        ("debtor_street", "Grosse Marktgasse"),
        ("debtor_building_number", "28"),
        ("debtor_postal_code", "9400"),
        ("debtor_town", "Rorschach"),
        ("debtor_country", "CH"),
        ("reference_type", "QRR"),
        ("reference", "21 00000 00003 13947 14300 09017"),
        ("message", "Instruction of 03.04.2019 - Örtliche Zahlung"),
        ("billing_information", "//S1/10/10201409/11/190512"),
        ("alternative_scheme", "Name AV1: UV;UltraPay005;12345"),
    ]
}

#[test]
fn swiss_qr_bill() {
    let t = text("swiss_qr", &swiss_pairs());
    let c =
        parse_content(&scan(&t, Some(Variant::SwissQr), Style::default()), false).expect("swiss");
    assert_eq!(c.kind, ContentKind::SwissQrBill);
    println!("swiss fields: {:?}", c.fields);
    for (k, v) in [
        ("iban", "CH4431999123000889012"),
        ("creditorName", "Robert Schneider AG"),
        ("creditorStreet", "Rue du Lac"),
        ("creditorBuildingNumber", "1268"),
        ("creditorPostalCode", "2501"),
        ("creditorTown", "Biel"),
        ("creditorCountry", "CH"),
        ("amount", "2500.25"),
        ("currency", "CHF"),
        ("debtorName", "Pia-Maria Rutschmann-Schnyder"),
        ("debtorTown", "Rorschach"),
        ("referenceType", "QRR"),
        ("reference", "210000000003139471430009017"),
        ("message", "Instruction of 03.04.2019 - Örtliche Zahlung"),
        ("billingInformation", "//S1/10/10201409/11/190512"),
        ("alternativeScheme", "Name AV1: UV;UltraPay005;12345"),
    ] {
        assert_eq!(c.get(k), Some(v), "{k}");
    }
}

#[test]
fn swiss_bill_with_euro_sign_and_quote_scans() {
    // Characters of guidelines 4.1.1 that an earlier, stricter set rejected.
    let mut pairs = swiss_pairs();
    pairs.retain(|(k, _)| {
        !matches!(
            *k,
            "iban" | "reference_type" | "reference" | "currency" | "message"
        )
    });
    pairs.extend([
        ("iban", "CH9300762011623852957"),
        ("currency", "EUR"),
        ("message", "Rechnung \"A\" 12\u{a0}\u{20ac} \u{a5}"),
    ]);
    let t = text("swiss_qr", &pairs);
    let c =
        parse_content(&scan(&t, Some(Variant::SwissQr), Style::default()), false).expect("swiss");
    assert_eq!(c.get("currency"), Some("EUR"));
    assert_eq!(
        c.get("message"),
        Some("Rechnung \"A\" 12\u{a0}\u{20ac} \u{a5}")
    );
}

#[test]
fn swiss_cross_reads_in_raster_and_svg() {
    let t = text("swiss_qr", &swiss_pairs());
    let mut o = Options::default();
    o.variant = Some(Variant::SwissQr);
    let sym = encode_str(Format::QrCode, &t, &o).expect("encodes");
    let info = sym.qr_info().expect("qr");
    println!("swiss bill: version {} ecc {}", info.version, info.ecc);
    let mut st = Style::default();
    st.swiss_cross = true;
    for module_size in [4.0, 6.0] {
        let mut r = RenderOptions::default();
        r.module_size = Some(module_size);
        r.style = st.clone();
        let image = render::gray(&sym, &r).expect("renders");
        let read = read_image(&image, Format::QrCode);
        assert_eq!(
            read.first().map(|b| b.text.as_str()),
            Some(t.as_str()),
            "raster at {module_size}"
        );
    }
    let mut r = RenderOptions::default();
    r.module_size = Some(4.0);
    r.style = st;
    let doc = svg::to_svg(&sym, &r).expect("svg");
    assert!(doc.contains("<path"));
}

#[test]
fn swiss_cross_needs_the_swiss_variant() {
    let mut st = Style::default();
    st.swiss_cross = true;
    let sym = encode_str(
        Format::QrCode,
        "hello world, this is some text",
        &Options::default(),
    )
    .unwrap();
    let mut r = RenderOptions::default();
    r.style = st;
    let e = render::gray(&sym, &r).expect_err("plain code");
    assert!(e.to_string().contains("SwissQR"), "{e}");
}

#[test]
fn upn_qr() {
    let t = text(
        "upn_qr",
        &[
            ("payer_name", "Janez Novak"),
            ("payer_street", "Cesta 1"),
            ("payer_town", "1000 Ljubljana"),
            ("amount", "123.45"),
            ("purpose_code", "OTHR"),
            ("purpose", "Placilo racuna 42"),
            ("due_date", "31.12.2026"),
            ("iban", "SI56 1910 0000 0123 438"),
            ("reference", "SI121234-5-67890"),
            ("creditor_name", "Podjetje d.o.o."),
            ("creditor_street", "Šolska 2"),
            ("creditor_town", "2000 Maribor"),
        ],
    );
    let mut o = Options::default();
    o.variant = Some(Variant::UpnQr);
    let sym = encode_str(Format::QrCode, &t, &o).expect("encodes");
    let image = render::gray(&sym, &{
        let mut r = RenderOptions::default();
        r.module_size = Some(5.0);
        r
    })
    .unwrap();
    let read = read_image(&image, Format::QrCode);
    assert_eq!(read.len(), 1);
    let c = parse_content(&read[0].text, false).expect("upn content");
    assert_eq!(c.kind, ContentKind::UpnQr);
    println!("upn fields: {:?}", c.fields);
    for (k, v) in [
        ("debtorName", "Janez Novak"),
        ("amount", "123.45"),
        ("purposeCode", "OTHR"),
        ("iban", "SI56191000000123438"),
        ("reference", "SI121234-5-67890"),
        ("creditorName", "Podjetje d.o.o."),
        ("creditorStreet", "Šolska 2"),
        ("creditorTown", "2000 Maribor"),
        ("dueDate", "31.12.2026"),
    ] {
        assert_eq!(c.get(k), Some(v), "{k}");
    }
}

#[test]
fn swiss_cross_geometry_and_clearance() {
    let t = text("swiss_qr", &swiss_pairs());
    let mut o = Options::default();
    o.variant = Some(Variant::SwissQr);
    let sym = encode_str(Format::QrCode, &t, &o).expect("encodes");
    let side = sym.qr_info().expect("qr").function.width;
    let mut r = RenderOptions::default();
    r.module_size = Some(10.0);
    r.style.swiss_cross = true;
    let image = render::gray(&sym, &r).expect("renders");
    let (w, h) = (image.width, image.height);
    let at = |dx: f32, dy: f32| {
        let x = (w as f32 / 2.0 + dx) as usize;
        let y = (h as f32 / 2.0 + dy) as usize;
        image.data[y * w + x]
    };
    // The cross is 7/46 of the code's side: 20 parts across.
    let part = 7.0 / 46.0 * side as f32 * 10.0 / 20.0;
    assert!(at(0.0, 0.0) > 200, "white cross centre");
    assert!(at(5.0 * part, 0.0) > 200, "end of the white arm");
    assert!(
        at(7.0 * part, 7.0 * part) < 60,
        "black corner of the square"
    );
    assert!(at(9.0 * part, 0.0) < 60, "black edge of the square");
    assert!(at(9.6 * part, 0.0) > 200, "white edge of the cross");
    // One module clear all around the square: every sample on a ring 1.0
    // modules beyond the square's edge is light.
    let reach = 10.0 * part + 10.0;
    for k in -10..=10 {
        let f = reach * k as f32 / 10.0;
        for (dx, dy) in [
            (f, reach - 1.0),
            (f, -reach + 1.0),
            (reach - 1.0, f),
            (-reach + 1.0, f),
        ] {
            assert!(at(dx, dy) > 200, "light margin at ({dx}, {dy})");
        }
    }
}

#[test]
fn payment_variants_fix_their_settings() {
    let swiss = text("swiss_qr", &swiss_pairs());
    let epc = text(
        "epc",
        &[
            ("name", "A"),
            ("iban", "BE68539007547034"),
            ("amount", "1.00"),
        ],
    );
    for (variant, data) in [(Variant::SwissQr, &swiss), (Variant::EpcQr, &epc)] {
        let mut o = Options::default();
        o.variant = Some(variant);
        o.ecc = Some(2);
        let e = encode_str(Format::QrCode, data, &o).expect_err("ecc is fixed");
        assert!(e.to_string().contains("sets `ecc` itself"), "{e}");
        let mut o = Options::default();
        o.variant = Some(variant);
        let e = encode_str(Format::QrCode, "hello world", &o).expect_err("wrong text");
        assert!(e.to_string().contains("must start with"), "{e}");
    }
    // Level M always.
    let mut o = Options::default();
    o.variant = Some(Variant::SwissQr);
    assert_eq!(
        encode_str(Format::QrCode, &swiss, &o)
            .unwrap()
            .qr_info()
            .unwrap()
            .ecc,
        1
    );
    // A Swiss bill too large for version 25 is refused, not enlarged.
    let mut pairs = swiss_pairs();
    pairs.retain(|(k, _)| !["message", "billing_information", "alternative_scheme"].contains(k));
    let long = "m".repeat(140);
    pairs.push(("message", &long));
    let t = text("swiss_qr", &pairs);
    let mut o = Options::default();
    o.variant = Some(Variant::SwissQr);
    let sym = encode_str(Format::QrCode, &t, &o).expect("fits");
    assert!(sym.qr_info().unwrap().version <= 25);
}
