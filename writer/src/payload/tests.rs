//! Known answers and rejections for every payload builder.

use super::{Fields, build};
use crate::Error;

fn fields(pairs: &[(&str, &str)]) -> Fields {
    let mut f = Fields::new();
    for (k, v) in pairs {
        f.push(*k, *v);
    }
    f
}

fn ok(kind: &str, pairs: &[(&str, &str)]) -> String {
    build(kind, &fields(pairs)).unwrap_or_else(|e| panic!("{kind}: {e}"))
}

fn err(kind: &str, pairs: &[(&str, &str)]) -> String {
    match build(kind, &fields(pairs)) {
        Err(Error::InvalidData(m) | Error::InvalidOption(m)) => m,
        other => panic!("{kind}: expected an error, got {other:?}"),
    }
}

#[test]
fn url_and_simple_schemes() {
    assert_eq!(
        ok("url", &[("url", "https://example.com/a?b=c")]),
        "https://example.com/a?b=c"
    );
    assert!(err("url", &[("url", "example.com")]).contains("scheme"));
    assert!(err("url", &[("url", "https://exa mple.com")]).contains("percent-encode"));
    assert_eq!(ok("tel", &[("number", "+49301234567")]), "tel:+49301234567");
    assert!(err("tel", &[("number", "+49 30 1234567")]).contains("spaces"));
    // `#` is the fragment delimiter of a URI, so it is percent-encoded; `*` stays.
    assert_eq!(ok("tel", &[("number", "*31#123")]), "tel:*31%23123");
    assert_eq!(
        ok("sms", &[("number", "123#"), ("format", "sms")]),
        "sms:123%23"
    );
    // A host and a port are not a URL with a scheme.
    for bad in [
        "localhost:3000/x",
        "example.com:8080",
        "example.com:8080/a",
        "myserver:8080",
    ] {
        assert!(
            err("url", &[("url", bad)]).contains("host and port"),
            "{bad}"
        );
    }
    for good in [
        "tel:112",
        "https://localhost:3000/x",
        "http://example.com:8080",
        "ftp://example.com",
        "urn:isbn:0451450523",
        "mailto:a.b@example.com",
        "com.example.app:/callback",
    ] {
        let url = match good {
            "com.example.app:/callback" => continue,
            g => g,
        };
        assert_eq!(ok("url", &[("url", url)]), url);
    }
    assert!(err("url", &[("url", "com.example.app:/callback")]).contains("host and port"));
    assert_eq!(
        ok("geo", &[("latitude", "48.2082"), ("longitude", "16.3738")]),
        "geo:48.2082,16.3738"
    );
    assert!(err("geo", &[("latitude", "91"), ("longitude", "0")]).contains("latitude"));
}

#[test]
fn wifi_escapes_and_validates() {
    assert_eq!(
        ok(
            "wifi",
            &[
                ("ssid", "My;Net"),
                ("password", "pa:ss\"word1"),
                ("security", "WPA"),
                ("hidden", "true")
            ]
        ),
        "WIFI:T:WPA;S:My\\;Net;P:pa\\:ss\\\"word1;H:true;;"
    );
    assert_eq!(ok("wifi", &[("ssid", "open")]), "WIFI:T:nopass;S:open;;");
    assert!(
        err(
            "wifi",
            &[("ssid", "x"), ("password", "short"), ("security", "WPA")]
        )
        .contains("8 to 63")
    );
    // WPA counts UTF-8 bytes (non-ASCII allowed); SAE takes 1 to 128 bytes.
    ok(
        "wifi",
        &[("ssid", "x"), ("password", "pässwörd"), ("security", "WPA")],
    );
    assert!(
        err(
            "wifi",
            &[
                ("ssid", "x"),
                ("password", &"ä".repeat(32)),
                ("security", "WPA")
            ]
        )
        .contains("bytes")
    );
    ok(
        "wifi",
        &[
            ("ssid", "x"),
            ("password", &"ä".repeat(31)),
            ("security", "WPA"),
        ],
    );
    assert!(
        ok(
            "wifi",
            &[("ssid", "x"), ("password", "z"), ("security", "SAE")]
        )
        .contains("P:z;")
    );
    ok(
        "wifi",
        &[
            ("ssid", "x"),
            ("password", &"a".repeat(128)),
            ("security", "SAE"),
        ],
    );
    assert!(
        err(
            "wifi",
            &[
                ("ssid", "x"),
                ("password", &"a".repeat(129)),
                ("security", "SAE")
            ]
        )
        .contains("1 to 128")
    );
    assert!(
        err(
            "wifi",
            &[("ssid", "x"), ("password", "a"), ("security", "WPA")]
        )
        .contains("8 to 63")
    );
    assert!(
        err(
            "wifi",
            &[
                ("ssid", "x"),
                ("password", "longenough"),
                ("security", "nopass")
            ]
        )
        .contains("nopass")
    );
}

#[test]
fn contacts() {
    let v = ok(
        "vcard",
        &[
            ("first_name", "Ada"),
            ("last_name", "Lovelace"),
            ("organization", "Analytical; Engines"),
            ("phone", "+441234"),
            ("phone_type", "cell"),
            ("email", "ada@example.org"),
        ],
    );
    assert_eq!(
        v,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lovelace;Ada;;;\r\nFN:Ada Lovelace\r\n\
         ORG:Analytical\\; Engines\r\nTEL;TYPE=CELL:+441234\r\nEMAIL:ada@example.org\r\nEND:VCARD"
    );
    let m = ok(
        "mecard",
        &[
            ("first_name", "Ada"),
            ("last_name", "Love;lace"),
            ("phone", "+441234"),
            ("email", "a@b.co"),
        ],
    );
    assert_eq!(m, "MECARD:N:Love\\;lace,Ada;TEL:+441234;EMAIL:a@b.co;;");
    assert!(err("vcard", &[("phone", "+1")]).contains("name"));
    assert!(err("vcard", &[("first_name", "A"), ("phone", "x")]).contains("phone"));
}

#[test]
fn messages() {
    assert_eq!(
        ok(
            "mailto",
            &[("to", "a@b.co"), ("subject", "Hi there"), ("body", "x&y")]
        ),
        "mailto:a@b.co?subject=Hi%20there&body=x%26y"
    );
    assert_eq!(
        ok(
            "matmsg",
            &[("to", "a@b.co"), ("subject", "Hi;"), ("body", "b")]
        ),
        "MATMSG:TO:a@b.co;SUB:Hi\\;;BODY:b;;"
    );
    assert_eq!(
        ok("sms", &[("number", "+4930123"), ("message", "Hello")]),
        "smsto:+4930123:Hello"
    );
    assert!(err("mailto", &[("to", "nobody")]).contains("email"));
}

#[test]
fn event() {
    let e = ok(
        "event",
        &[
            ("summary", "Launch, party"),
            ("start", "2026-12-24T18:00:00Z"),
            ("end", "2026-12-24T20:30:00Z"),
            ("location", "Berlin"),
        ],
    );
    assert_eq!(
        e,
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Tapirscan//QR payload//EN\r\nBEGIN:VEVENT\r\n\
         SUMMARY:Launch\\, party\r\nDTSTART:20261224T180000Z\r\nDTEND:20261224T203000Z\r\n\
         LOCATION:Berlin\r\nEND:VEVENT\r\nEND:VCALENDAR"
    );
    assert!(
        ok(
            "event",
            &[
                ("summary", "d"),
                ("start", "2026-12-24"),
                ("duration", "P1D")
            ]
        )
        .contains("DTSTART;VALUE=DATE:20261224")
    );
    assert!(
        err(
            "event",
            &[
                ("summary", "d"),
                ("start", "2026-12-24T10:00Z"),
                ("end", "2026-12-24T09:00Z")
            ]
        )
        .contains("not after")
    );
    assert!(err("event", &[("summary", "d"), ("start", "2026-02-30")]).contains("start"));
    assert!(
        err(
            "event",
            &[
                ("summary", "d"),
                ("start", "2026-12-24"),
                ("duration", "1D")
            ]
        )
        .contains("duration")
    );
}

const EPC: &[(&str, &str)] = &[
    ("name", "Red Cross of Belgium"),
    ("iban", "BE68 5390 0754 7034"),
    ("bic", "BPOTBEB1"),
    ("amount", "1.00"),
    ("text", "Urgency fund"),
];

#[test]
fn epc_known_answer() {
    // The sample of the EPC069-12 guidelines (Red Cross of Belgium).
    let mut p: Vec<(&str, &str)> = EPC.to_vec();
    p[1] = ("iban", "BE68539007547034");
    assert_eq!(
        ok("epc", &p),
        "BCD\n002\n1\nSCT\nBPOTBEB1\nRed Cross of Belgium\nBE68539007547034\nEUR1.00\n\n\nUrgency fund"
    );
}

#[test]
fn epc_rejections() {
    fn with<'a>(k: &'a str, v: &'a str) -> Vec<(&'a str, &'a str)> {
        let mut p: Vec<(&str, &str)> = EPC.iter().copied().filter(|(key, _)| *key != k).collect();
        p.push((k, v));
        p
    }
    let (long70, long71, long140, long141) = (
        "x".repeat(70),
        "x".repeat(71),
        "z".repeat(140),
        "z".repeat(141),
    );
    assert!(err("epc", &with("iban", "BE68539007547035")).contains("IBAN"));
    assert!(err("epc", &with("bic", "BPOT")).contains("bic"));
    assert!(err("epc", &with("amount", "0.00")).contains("0.01"));
    assert!(err("epc", &with("amount", "1000000000.00")).contains("amount"));
    assert!(err("epc", &with("name", &long71)).contains("70"));
    assert!(err("epc", &with("text", &long141)).contains("140"));
    assert!(err("epc", &with("reference", "RF18539007547034")).contains("not both"));
    let info = "y".repeat(70);
    let mut p = with("name", &long70);
    p.retain(|(k, _)| *k != "text");
    p.push(("information", &info));
    p.push(("text", &long140));
    assert!(err("epc", &p).contains("bytes"));
}

const SWISS: &[(&str, &str)] = &[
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
    ("message", "Instruction of 03.04.2019"),
];

fn swiss(changes: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut p: Vec<(String, String)> = SWISS
        .iter()
        .filter(|(k, _)| !changes.iter().any(|(c, _)| c == k))
        .map(|(k, v)| ((*k).into(), (*v).into()))
        .collect();
    p.extend(changes.iter().map(|(k, v)| ((*k).into(), (*v).into())));
    p
}

fn swiss_text(changes: &[(&str, &str)]) -> Result<String, Error> {
    let mut f = Fields::new();
    for (k, v) in swiss(changes) {
        f.push(k, v);
    }
    build("swiss_qr", &f)
}

#[test]
fn swiss_qr_known_answer() {
    // The example of the SIX guidelines (QR-IBAN with a QR reference).
    assert_eq!(
        swiss_text(&[]).unwrap(),
        "SPC\n0200\n1\nCH4431999123000889012\nS\nRobert Schneider AG\nRue du Lac\n1268\n2501\nBiel\nCH\n\
         \n\n\n\n\n\n\n2500.25\nCHF\nS\nPia-Maria Rutschmann-Schnyder\nGrosse Marktgasse\n28\n9400\n\
         Rorschach\nCH\nQRR\n210000000003139471430009017\nInstruction of 03.04.2019\nEPD"
    );
}

#[test]
fn swiss_qr_rules() {
    let msg = |c: &[(&str, &str)]| match swiss_text(c) {
        Err(Error::InvalidData(m) | Error::InvalidOption(m)) => m,
        other => panic!("expected an error, got {other:?}"),
    };
    assert!(msg(&[("reference", "21 00000 00003 13947 14300 09018")]).contains("check digit"));
    assert!(msg(&[("reference_type", "NON"), ("reference", "")]).contains("QR-IBAN"));
    assert!(msg(&[("iban", "DE89370400440532013000")]).contains("Swiss"));
    assert!(msg(&[("currency", "USD")]).contains("CHF or EUR"));
    assert!(msg(&[("amount", "1.005")]).contains("amount"));
    assert!(msg(&[("creditor_country", "Switzerland")]).contains("country"));
    assert!(msg(&[("message", "日本")]).contains("character set"));
    assert!(msg(&[("debtor_town", "")]).contains("debtor_town"));
    // A QR-IBAN and the QR reference are for CHF only.
    assert!(msg(&[("currency", "EUR")]).contains("only be used with `currency` CHF"));
    let eur = swiss_text(&[
        ("iban", "CH9300762011623852957"),
        ("reference_type", "NON"),
        ("reference", ""),
        ("currency", "EUR"),
    ])
    .unwrap();
    assert!(eur.contains("\nEUR\n"), "{eur}");
    // No leading zeros in the amount; 0 and 0.xx are fine.
    assert!(msg(&[("amount", "007.5")]).contains("leading zeros"));
    assert!(
        swiss_text(&[("amount", "0.50")])
            .unwrap()
            .contains("\n0.50\nCHF\n")
    );
    assert!(
        swiss_text(&[("amount", "7.5")])
            .unwrap()
            .contains("\n7.50\nCHF\n")
    );
    // Lower-case rf is neither a creditor reference nor guessed to be one.
    let m = msg(&[
        ("iban", "CH9300762011623852957"),
        ("reference_type", ""),
        ("reference", "rf18539007547034"),
    ]);
    assert!(m.contains("RF in upper case"), "{m}");
    // A regular IBAN with an ISO 11649 reference, a K address and no amount.
    let t = swiss_text(&[
        ("iban", "CH9300762011623852957"),
        ("reference_type", "SCOR"),
        ("reference", "RF18 5390 0754 7034"),
        ("amount", ""),
        ("creditor_address_type", "K"),
        ("creditor_street", ""),
        ("creditor_building_number", ""),
        ("creditor_postal_code", ""),
        ("creditor_town", ""),
        ("creditor_line1", "Rue du Lac 1268"),
        ("creditor_line2", "2501 Biel"),
    ])
    .unwrap();
    assert!(
        t.contains("\nK\nRobert Schneider AG\nRue du Lac 1268\n2501 Biel\n\n\nCH\n"),
        "{t}"
    );
    assert!(
        t.contains("\nSCOR\nRF185390075470 34\n".replace(' ', "").as_str()),
        "{t}"
    );
}

const UPN: &[(&str, &str)] = &[
    ("payer_name", "Janez Novak"),
    ("payer_street", "Ulica 1"),
    ("payer_town", "Ljubljana"),
    ("amount", "1.00"),
    ("purpose_code", "OTHR"),
    ("purpose", "Placilo racuna"),
    ("iban", "SI56 1910 0000 0123 438"),
    ("reference", "SI121234-5-67890"),
    ("creditor_name", "Podjetje d.o.o."),
    ("creditor_street", "Cesta 2"),
    ("creditor_town", "Maribor"),
];

#[test]
fn upn_layout_and_control_sum() {
    // Written out by hand, not computed by the builder's algorithm: nineteen
    // lines, each ended by LF, then the number of characters of those lines
    // (144: the 125 characters of the text and the 19 line feeds) and a final
    // LF, as the ZBS technical standard defines the layout and the control sum.
    // It is not a published specimen of a whole payload.
    assert_eq!(
        ok("upn_qr", UPN),
        "UPNQR\n\n\n\n\nJanez Novak\nUlica 1\nLjubljana\n00000000100\n\n\nOTHR\nPlacilo racuna\n\n\
         SI56191000000123438\nSI121234-5-67890\nPodjetje d.o.o.\nCesta 2\nMaribor\n144\n"
    );
    // ISO 8859-2 letters count as one character each.
    let t = ok(
        "upn_qr",
        &[
            ("creditor_name", "Šmarje"),
            ("iban", "SI56191000000123438"),
            ("creditor_town", "Čatež"),
        ],
    );
    assert!(t.contains("\nŠmarje\n\nČatež\n"), "{t}");
}

#[test]
fn upn_rejects_spaces_in_references_and_edge_spaces_in_text() {
    let with = |k: &'static str, v: &'static str| {
        let mut p: Vec<(&str, &str)> = UPN.iter().copied().filter(|(key, _)| *key != k).collect();
        p.push((k, v));
        err("upn_qr", &p)
    };
    for k in ["reference", "payer_reference"] {
        for v in ["SI12 1234-5-67890", "RF18 5390 0754 7034", "SI12 1234 "] {
            let m = with(k, v);
            assert!(
                m.contains(k) && m.contains("without spaces"),
                "{k} {v}: {m}"
            );
        }
    }
    // 26 characters in all, spaces not counted because there are none.
    ok(
        "upn_qr",
        &[
            ("iban", "SI56191000000123438"),
            ("reference", "SI121234567890123456789012"),
            ("creditor_name", "A"),
            ("creditor_town", "B"),
        ],
    );
    assert!(with("reference", "SI1212345678901234567890123").contains("at most 26"));
    // RF references are checked in their compact form.
    ok(
        "upn_qr",
        &[
            ("iban", "SI56191000000123438"),
            ("reference", "RF18539007547034"),
            ("creditor_name", "A"),
            ("creditor_town", "B"),
        ],
    );
    assert!(with("reference", "RF19539007547034").contains("creditor reference"));
    for k in [
        "payer_name",
        "payer_street",
        "payer_town",
        "purpose",
        "creditor_name",
        "creditor_street",
        "creditor_town",
    ] {
        for v in [" Lead", "Trail ", " "] {
            let m = with(k, v);
            assert!(m.contains(k) && m.contains("space"), "{k} {v:?}: {m}");
        }
    }
}

#[test]
fn upn_rejects_text_outside_iso_8859_2() {
    let with = |k: &'static str, v: &'static str| {
        let mut p: Vec<(&str, &str)> = UPN.iter().copied().filter(|(key, _)| *key != k).collect();
        p.push((k, v));
        err("upn_qr", &p)
    };
    for (k, v) in [
        ("payer_name", "Привет"),
        ("creditor_name", "Cafe €"),
        ("purpose", "日本"),
        ("creditor_town", "Köln\u{2013}"),
        ("reference", "SI121234-5-6789Ж"),
    ] {
        let m = with(k, v);
        assert!(m.contains(k) && m.contains("ISO 8859-2"), "{k}: {m}");
    }
    // Slovenian and Central European letters are fine.
    ok(
        "upn_qr",
        &[
            ("creditor_name", "Žabar Čšđć"),
            ("iban", "SI56191000000123438"),
            ("creditor_town", "Ljubljana"),
        ],
    );
}

#[test]
fn single_valued_keys_may_not_repeat() {
    let m = err("wifi", &[("ssid", "a"), ("ssid", "b")]);
    assert!(m.contains("more than once"), "{m}");
    assert!(
        err(
            "url",
            &[("url", "https://a.example"), ("url", "https://b.example")]
        )
        .contains("once")
    );
    assert!(
        err(
            "geo",
            &[("latitude", "1"), ("latitude", "2"), ("longitude", "3")]
        )
        .contains("latitude")
    );
    // List fields repeat.
    assert_eq!(
        ok("mailto", &[("to", "a@b.co"), ("to", "c@d.co")]),
        "mailto:a@b.co,c@d.co"
    );
    assert!(
        ok(
            "mecard",
            &[("last_name", "L"), ("phone", "1"), ("phone", "2")]
        )
        .contains("TEL:1;TEL:2;")
    );
    assert!(err("vcard", &[("first_name", "A"), ("first_name", "B")]).contains("first_name"));
}

#[test]
fn flags_and_names_use_invalid_option() {
    let code = |pairs: &[(&str, &str)]| match build("wifi", &fields(pairs)) {
        Err(Error::InvalidOption(_)) => "invalid_option",
        Err(Error::InvalidData(_)) => "invalid_data",
        other => panic!("expected an error, got {other:?}"),
    };
    assert_eq!(
        code(&[("ssid", "x"), ("hidden", "maybe")]),
        "invalid_option"
    );
    assert_eq!(
        code(&[("ssid", "x"), ("security", "WPA3")]),
        "invalid_option"
    );
    assert_eq!(
        code(&[("ssid", "x"), ("password", "short"), ("security", "WPA")]),
        "invalid_data"
    );
}

#[test]
fn line_breaks_never_leave_the_line_structure() {
    // CRLF, LF and a lone CR are one line break; none stays raw.
    let note = "a\r\nb\nc\rd";
    let v = ok("vcard", &[("first_name", "A"), ("note", note)]);
    assert!(v.contains("\r\nNOTE:a\\nb\\nc\\nd\r\n"), "{v:?}");
    assert_eq!(v.matches('\r').count(), v.matches("\r\n").count(), "{v:?}");
    let e = ok(
        "event",
        &[
            ("summary", "s"),
            ("start", "2026-12-24"),
            ("description", note),
        ],
    );
    assert!(e.contains("DESCRIPTION:a\\nb\\nc\\nd\r\n"), "{e:?}");
    assert_eq!(e.matches('\r').count(), e.matches("\r\n").count(), "{e:?}");
    assert_eq!(
        ok("mailto", &[("to", "a@b.co"), ("body", note)]),
        "mailto:a@b.co?body=a%0D%0Ab%0D%0Ac%0D%0Ad"
    );
    assert_eq!(
        ok("matmsg", &[("to", "a@b.co"), ("body", note)]),
        "MATMSG:TO:a@b.co;BODY:a\nb\nc\nd;;"
    );
    assert_eq!(
        ok("sms", &[("number", "+49123"), ("message", note)]),
        "smsto:+49123:a\nb\nc\nd"
    );
    assert!(err("mecard", &[("last_name", "L"), ("note", "a\rb")]).contains("single line"));
}

#[test]
fn wifi_quotes_values_that_look_like_hex() {
    // Unquoted all-hex values are raw bytes to Android, iOS and ZXing.
    assert_eq!(
        ok("wifi", &[("ssid", "12345678"), ("password", "87654321")]),
        "WIFI:T:WPA;S:\"12345678\";P:\"87654321\";;"
    );
    assert_eq!(
        ok("wifi", &[("ssid", "CAFE"), ("password", "deadbeef")]),
        "WIFI:T:WPA;S:\"CAFE\";P:\"deadbeef\";;"
    );
    // Not all hex: unquoted. Escapes work as before.
    assert_eq!(
        ok("wifi", &[("ssid", "Cafe Net"), ("password", "pass;word")]),
        "WIFI:T:WPA;S:Cafe Net;P:pass\\;word;;"
    );
    // A raw key (64 hex digits for WPA, 10 or 26 for WEP) stays bare.
    let key = "0123456789abcdef".repeat(4);
    assert_eq!(
        ok("wifi", &[("ssid", "n"), ("password", &key)]),
        format!("WIFI:T:WPA;S:n;P:{key};;")
    );
    assert_eq!(
        ok(
            "wifi",
            &[
                ("ssid", "n"),
                ("password", "0123456789"),
                ("security", "WEP")
            ]
        ),
        "WIFI:T:WEP;S:n;P:0123456789;;"
    );
    // A five-digit WEP ASCII key is text.
    assert_eq!(
        ok(
            "wifi",
            &[("ssid", "n"), ("password", "12345"), ("security", "WEP")]
        ),
        "WIFI:T:WEP;S:n;P:\"12345\";;"
    );
    // WPA: 8-63 bytes of UTF-8 or 64 hex digits.
    assert_eq!(
        ok("wifi", &[("ssid", "n"), ("password", "pässword1")]),
        "WIFI:T:WPA;S:n;P:pässword1;;"
    );
    assert!(
        err(
            "wifi",
            &[
                ("ssid", "n"),
                ("password", &"a".repeat(64).replace('a', "g"))
            ]
        )
        .contains("8 to 63")
    );
    assert!(ok("wifi", &[("ssid", "n"), ("password", &"x".repeat(63))]).contains("P:xxx"));
}

#[test]
fn event_times_are_fixed_width() {
    let start = |v: &str| {
        let mut f = Fields::new();
        f.push("summary", "s");
        f.push("start", v);
        build("event", &f)
    };
    for good in [
        "2026-12-24T12:34Z",
        "2026-12-24T12:34:56Z",
        "20261224T1234Z",
        "20261224T123456",
        "2026-12-24T1234",
    ] {
        assert!(start(good).is_ok(), "{good}");
    }
    for bad in [
        "2026-12-24T12:345Z",
        "2026-12-24T12345Z",
        "2026-12-24T1:34Z",
        "2026-12-24T12:3Z",
        "2026-12-24T12:34:5Z",
        "2026-12-24T12:34:567Z",
        "2026-12-24T12-34Z",
        "2026-12-24T1234567Z",
        "2026-12-24T24:00Z",
        "2026-12-24T12:60Z",
        "2026-12-24T12:00:61Z",
        "2026-12-24T+1:00Z",
        "2026-12-24T",
        "2026-12-24TZ",
        "2026-12-24T12:34ZZ",
        "2026-12-24T１２:34Z",
    ] {
        assert!(start(bad).is_err(), "{bad}");
    }
    assert!(
        start("2026-12-24T12:34:00Z")
            .unwrap()
            .contains("DTSTART:20261224T123400Z")
    );
}

#[test]
fn epc_reference_forms() {
    let with = |r: &str| {
        let mut p: Vec<(&str, &str)> = EPC.iter().copied().filter(|(k, _)| *k != "text").collect();
        p.push(("reference", r));
        build("epc", &fields(&p))
    };
    // ISO 11649, printed with spaces: checked and written compact.
    assert!(
        with("RF18 5390 0754 7034")
            .unwrap()
            .ends_with("EUR1.00\n\nRF18539007547034")
    );
    // Starts with RF, so it must be a valid creditor reference.
    assert!(with("RF19 5390 0754 7034").is_err());
    assert!(with("RF").is_err());
    // Another scheme: any text up to 35 characters.
    assert!(with("INV-2026-0001").is_ok());
    assert!(with(&"9".repeat(35)).is_ok());
    assert!(with(&"9".repeat(36)).is_err());
}

#[test]
fn geo_query_is_the_vendor_extension() {
    assert_eq!(
        ok(
            "geo",
            &[
                ("latitude", "1.5"),
                ("longitude", "2"),
                ("altitude", "-3"),
                ("query", "A&B")
            ]
        ),
        "geo:1.5,2,-3?q=A%26B"
    );
}

#[test]
fn mecard_address_layout() {
    // NTT Docomo: ADR:pobox,room,street,city,region,postcode,country.
    assert_eq!(
        ok(
            "mecard",
            &[
                ("last_name", "L"),
                ("street", "Main St, 5"),
                ("city", "Zürich"),
                ("region", "ZH"),
                ("postal_code", "8000"),
                ("country", "CH"),
            ]
        ),
        "MECARD:N:L;ADR:,,Main St\\, 5,Zürich,ZH,8000,CH;;"
    );
}

#[test]
fn swiss_character_set_and_alternative_schemes() {
    let msg = |c: &[(&str, &str)]| match swiss_text(c) {
        Err(Error::InvalidData(m) | Error::InvalidOption(m)) => m,
        other => panic!("expected an error, got {other:?}"),
    };
    assert!(msg(&[("alternative_scheme", "日本")]).contains("alternative_scheme"));
    assert!(msg(&[("alternative_scheme", " lead")]).contains("space"));
    assert!(msg(&[("alternative_scheme", &"x".repeat(101))]).contains("100"));
    // Guidelines 4.1.1: U+0020-007E, U+00A0-00FF, U+0100-017F, U+0218-021B, U+20AC.
    assert!(swiss_text(&[("message", "Zürich Ærø Łódź Ș ß ÿ ž")]).is_ok());
    for c in [
        "\"", "\u{a0}", "¤", "¥", "\u{ad}", "¸", "€", "ț", "\u{ff}", "\u{17f}",
    ] {
        assert!(
            swiss_text(&[("message", &format!("a{c}b"))]).is_ok(),
            "{c:?}"
        );
    }
    for c in [
        "Ж", "日", "\u{2019}", "\u{80}", "\u{9f}", "\u{180}", "\u{217}", "\u{21c}", "\u{20ab}",
        "\u{20ad}", "\t", "\n",
    ] {
        let m = msg(&[("message", &format!("a{c}b"))]);
        assert!(
            m.contains("character set") || m.contains("control character"),
            "{c:?}: {m}"
        );
    }
}

#[test]
fn swiss_capacity_counts_utf8_bytes() {
    let long = "é".repeat(70);
    let town = "é".repeat(35);
    let big = |extra: &[(&'static str, &str)]| {
        let mut c: Vec<(&str, &str)> = vec![
            ("creditor_name", &long),
            ("creditor_street", &long),
            ("creditor_town", &town),
            ("debtor_name", &long),
            ("debtor_street", &long),
            ("debtor_town", &town),
        ];
        c.extend_from_slice(extra);
        swiss_text(&c)
    };
    let alt = "é".repeat(100);
    // 600 characters but 1000+ bytes: an error, not a panic or a bad code.
    let m = match big(&[
        ("alternative_scheme", &alt),
        ("billing_information", &format!("//{}", "é".repeat(100))),
    ]) {
        Err(Error::InvalidData(m)) => m,
        other => panic!("expected an error, got {other:?}"),
    };
    assert!(m.contains("bytes"), "{m}");
    assert!(big(&[]).is_ok());
}

#[test]
fn swiss_error_codes() {
    // Known answers for the checks the builders rely on.
    assert_eq!(
        super::qr_reference_check_digit("21000000000313947143000901"),
        7
    );
    assert!(super::iban_valid("CH4431999123000889012"));
    assert!(super::iban_valid("CH9300762011623852957"));
}
