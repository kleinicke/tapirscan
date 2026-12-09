//! Styled QR Codes read back: every module and eye shape, with and without an
//! eye color, small and large, upright and turned; logos up to the cap the
//! writer allows; and the guard rails that keep a styled code scannable.

use tapirscan_write::{
    EyeShape, Format, Image, Logo, ModuleShape, Options, RenderOptions, Style, Symbol, Variant,
    encode, encode_str, render, svg,
};
use tapirscan_write_roundtrip::{Rng, read_image};

const SHORT: &str = "https://example.com/a";
const LONG: &str = "Styled QR Codes only change how modules are drawn: this longer text makes a \
bigger symbol with alignment patterns, https://example.com/styles?id=1234567890&x=yz";
const ORANGE: [u8; 4] = [200, 60, 10, 255];

const MODULES: [ModuleShape; 3] = [ModuleShape::Square, ModuleShape::Rounded, ModuleShape::Dots];
const EYES: [EyeShape; 3] = [EyeShape::Square, EyeShape::Rounded, EyeShape::Circle];

fn options(ecc: Option<u8>, version: Option<u8>, logo: bool) -> Options {
    let mut o = Options::default();
    o.ecc = ecc;
    o.version = version;
    o.logo = logo;
    o
}

fn style(module: ModuleShape, eye: EyeShape, eye_color: Option<[u8; 4]>) -> Style {
    let mut s = Style::default();
    s.module_shape = module;
    s.eye_shape = eye;
    s.eye_color = eye_color;
    s
}

fn render_options(style: Style, module_size: f32, rotate: f32) -> RenderOptions {
    let mut o = RenderOptions::default();
    o.module_size = Some(module_size);
    o.rotate = rotate;
    o.style = style;
    o
}

/// A logo of random opaque pixels: the hardest picture to leave in the code.
fn noise_logo(size: f32, margin: f32, round: bool) -> Logo {
    let mut rng = Rng::new(7);
    let edge = 64u32;
    let mut rgba = Vec::new();
    for _ in 0..edge * edge {
        let v = if rng.next_u64() & 1 == 0 { 0 } else { 255 };
        rgba.extend([v, v, v, 255]);
    }
    let mut logo = Logo::new(edge, edge, rgba);
    logo.size = size;
    logo.margin = margin;
    logo.round = round;
    logo
}

fn reads(image: &Image, text: &str) -> bool {
    read_image(image, Format::QrCode)
        .iter()
        .any(|b| b.text == text)
}

fn symbol(text: &str, o: &Options) -> Symbol {
    encode_str(Format::QrCode, text, o).expect("encodes")
}

#[test]
fn every_shape_reads_back() {
    let mut misses = Vec::new();
    for text in [SHORT, LONG] {
        for ecc in [1, 3] {
            let sym = symbol(text, &options(Some(ecc), None, false));
            for module in MODULES {
                for eye in EYES {
                    for eye_color in [None, Some(ORANGE)] {
                        for module_size in [4.0, 3.0] {
                            for rotate in [0.0, 15.0] {
                                let st = style(module, eye, eye_color);
                                let o = render_options(st, module_size, rotate);
                                for gray in [false, true] {
                                    let image = if gray {
                                        render::gray(&sym, &o)
                                    } else {
                                        render::rgba(&sym, &o)
                                    }
                                    .expect("renders");
                                    if !reads(&image, text) {
                                        misses.push(format!(
                                            "{} ecc {ecc} {module:?} {eye:?} {eye_color:?} \
                                             {module_size}px {rotate} gray={gray}",
                                            text.len()
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(misses.is_empty(), "not read: {misses:#?}");
}

#[test]
fn logos_up_to_the_cap_read_back() {
    // (version, sizes tried): the guard rails take the large ones out.
    let mut misses = Vec::new();
    let mut accepted = 0;
    let mut rejected = 0;
    for version in [5u8, 6, 14, 17, 20, 28] {
        let text = "https://example.com/logo-test";
        let sym = symbol(text, &options(None, Some(version), true));
        assert_eq!(sym.qr_info().expect("qr info").ecc, 3, "logo defaults to H");
        for size in [0.08, 0.12, 0.16, 0.20, 0.24, 0.30] {
            for (margin, round) in [(1.0, false), (0.0, false), (1.0, true)] {
                let st = {
                    let mut s = style(ModuleShape::Rounded, EyeShape::Rounded, Some(ORANGE));
                    s.logo = Some(noise_logo(size, margin, round));
                    s
                };
                let o = render_options(st, 4.0, 0.0);
                if render::rgba(&sym, &o).is_err() {
                    rejected += 1;
                    continue;
                }
                accepted += 1;
                for (module_size, rotate) in [(4.0, 0.0), (3.0, 0.0), (4.0, 15.0), (3.0, 15.0)] {
                    let mut o = o.clone();
                    o.module_size = Some(module_size);
                    o.rotate = rotate;
                    let image = render::rgba(&sym, &o).expect("renders");
                    if !reads(&image, text) {
                        misses.push(format!(
                            "v{version} size {size} margin {margin} round {round} \
                             {module_size}px rotate {rotate}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        accepted > 20 && rejected > 10,
        "{accepted} accepted, {rejected} rejected"
    );
    assert!(misses.is_empty(), "not read: {misses:#?}");
}

#[test]
fn logo_works_with_every_module_shape() {
    let text = "https://example.com/logo-test";
    let sym = symbol(text, &options(None, Some(17), true));
    for module in MODULES {
        let mut st = style(module, EyeShape::Circle, None);
        st.logo = Some(noise_logo(0.18, 1.0, true));
        for module_size in [4.0, 3.0] {
            let image =
                render::rgba(&sym, &render_options(st.clone(), module_size, 0.0)).expect("renders");
            assert!(reads(&image, text), "{module:?} {module_size}px");
        }
    }
}

fn err(r: Result<impl Sized, tapirscan_write::Error>) -> String {
    match r {
        Err(tapirscan_write::Error::InvalidOption(m)) => m,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("expected InvalidOption"),
    }
}

#[test]
fn guard_rails_reject_what_would_not_scan() {
    // A logo on a small symbol.
    let small = symbol("x", &options(None, None, true));
    let mut st = Style::default();
    st.logo = Some(noise_logo(0.2, 1.0, false));
    let o = render_options(st.clone(), 4.0, 0.0);
    assert!(err(render::rgba(&small, &o)).starts_with("logo needs a larger symbol"));
    assert!(err(svg::to_svg(&small, &o)).starts_with("logo needs a larger symbol"));
    assert!(err(render::gray(&small, &o)).contains("larger symbol"));
    assert!(err(render::margins(&small, &o)).contains("larger symbol"));

    // Too large for the error correction at level L, fine at H.
    let big_l = symbol("x", &options(Some(0), Some(20), false));
    assert!(err(render::rgba(&big_l, &o)).starts_with("logo is too large"));
    let big_h = symbol("x", &options(Some(3), Some(20), false));
    assert!(render::rgba(&big_h, &o).is_ok());
    st.logo = Some(noise_logo(0.6, 1.0, false));
    let m = err(render::rgba(&big_h, &render_options(st, 4.0, 0.0)));
    assert!(
        m.contains("too large") || m.contains("larger symbol"),
        "{m}"
    );

    // Low contrast and mixed polarity.
    let sym = symbol(SHORT, &Options::default());
    let mut o = render_options(style(ModuleShape::Dots, EyeShape::Square, None), 4.0, 0.0);
    o.foreground = [190, 190, 190, 255];
    assert!(err(render::rgba(&sym, &o)).contains("contrast"));
    let mut o = render_options(
        style(
            ModuleShape::Square,
            EyeShape::Rounded,
            Some([250, 250, 200, 255]),
        ),
        4.0,
        0.0,
    );
    assert!(err(svg::to_svg(&sym, &o)).contains("eye_color"));
    o.style.eye_color = Some([255, 255, 255, 255]);
    o.background = [120, 120, 120, 255];
    o.foreground = [0, 0, 0, 255];
    assert!(err(render::rgba(&sym, &o)).contains("darker"));
}

#[test]
fn other_formats_reject_styles() {
    let o = render_options(style(ModuleShape::Dots, EyeShape::Square, None), 4.0, 0.0);
    for (format, text) in [
        (Format::MicroQrCode, "12345"),
        (Format::RmQrCode, "RMQR"),
        (Format::DataMatrix, "DM"),
        (Format::Code128, "C128"),
    ] {
        let sym = encode_str(format, text, &Options::default()).expect("encodes");
        let m = err(render::rgba(&sym, &o));
        assert!(m.ends_with("does not take `module_shape`"), "{format}: {m}");
        assert!(svg::to_svg(&sym, &o).is_err());
    }
}

/// 64-bit FNV-1a, to pin output bytes.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// (symbol, case, RGBA, gray, SVG) hashes of the plain renderer's output,
/// captured from the release before styles existed (3 px modules; `rot15` is
/// turned 15 degrees; `alpha` has a transparent background, `rot15alpha` a
/// translucent colored one). A default `Style` must keep drawing exactly this.
const PLAIN: [(&str, &str, u64, u64, u64); 8] = [
    (
        "qr",
        "plain",
        0x5e8e_5151_99c6_50c9,
        0x1fe8_81f4_b97b_7500,
        0xca11_2b8b_72b0_c9fc,
    ),
    (
        "qr",
        "rot15",
        0xac5c_1bfb_6e41_96d5,
        0x3bb6_01e9_0311_bbd9,
        0xb6bf_ae82_75e4_e1c8,
    ),
    (
        "qr",
        "alpha",
        0xccd1_c9c5_d7a4_ebd4,
        0x1fe8_81f4_b97b_7500,
        0xb793_db4c_cd05_9be4,
    ),
    (
        "qr",
        "rot15alpha",
        0x976e_2cc6_55a8_129b,
        0xf966_fe1f_aee7_381c,
        0x11f8_bd75_e5c2_5a47,
    ),
    (
        "c128",
        "plain",
        0xc6c8_eb8d_c95b_13f5,
        0xf09d_26ab_46b1_1369,
        0x4092_ee48_099a_a076,
    ),
    (
        "c128",
        "rot15",
        0x9abd_58f4_020d_0655,
        0xd34f_35d9_6a7d_8029,
        0x73b3_714e_2527_6b3c,
    ),
    (
        "c128",
        "alpha",
        0x2f7b_a241_8031_f055,
        0xf09d_26ab_46b1_1369,
        0xf986_df11_96e5_a7ae,
    ),
    (
        "c128",
        "rot15alpha",
        0x7956_93bf_f2d7_da55,
        0xdeae_dce7_e90c_f9bd,
        0x907a_df9f_dcd4_540f,
    ),
];

#[test]
fn unstyled_renders_do_not_change() {
    for (name, format, text) in [
        ("qr", Format::QrCode, SHORT),
        ("c128", Format::Code128, "TAPIR-123"),
    ] {
        let sym = encode_str(format, text, &Options::default()).expect("encodes");
        for (case, rotate, background) in [
            ("plain", 0.0, [255, 255, 255, 255]),
            ("rot15", 15.0, [255, 255, 255, 255]),
            ("alpha", 0.0, [255, 255, 255, 0]),
            ("rot15alpha", 15.0, [10, 20, 30, 128]),
        ] {
            let mut o = RenderOptions::default();
            o.module_size = Some(3.0);
            o.rotate = rotate;
            o.background = background;
            let got = (
                fnv1a(&render::rgba(&sym, &o).unwrap().data),
                fnv1a(&render::gray(&sym, &o).unwrap().data),
                fnv1a(svg::to_svg(&sym, &o).unwrap().as_bytes()),
            );
            let &(_, _, rgba, gray, svg) = PLAIN
                .iter()
                .find(|p| p.0 == name && p.1 == case)
                .expect("pinned");
            assert_eq!(got, (rgba, gray, svg), "{name} {case}");
            // An explicit default style is the same code.
            o.style = Style::default();
            assert_eq!(fnv1a(&render::rgba(&sym, &o).unwrap().data), rgba);
        }
    }
}

#[test]
fn styled_output_is_deterministic() {
    let mut st = style(ModuleShape::Rounded, EyeShape::Circle, Some(ORANGE));
    st.logo = Some(noise_logo(0.16, 1.0, true));
    let sym = symbol(LONG, &options(None, Some(20), true));
    let o = render_options(st, 3.5, 12.0);
    assert_eq!(
        render::rgba(&sym, &o).unwrap().to_png(),
        render::rgba(&sym, &o).unwrap().to_png()
    );
    assert_eq!(
        svg::to_svg(&sym, &o).unwrap(),
        svg::to_svg(&sym, &o).unwrap()
    );
}

#[test]
fn transparent_background_stays_transparent() {
    let sym = symbol(SHORT, &Options::default());
    let mut o = render_options(
        style(ModuleShape::Rounded, EyeShape::Circle, None),
        4.0,
        0.0,
    );
    o.background = [255, 255, 255, 0];
    let image = render::rgba(&sym, &o).unwrap();
    // The quiet zone is fully transparent and the ink fully opaque.
    assert_eq!(&image.data[..4], &[255, 255, 255, 0]);
    assert!(
        image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] == 255 && p[0] == 0)
    );
    assert!(image.data.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
    let doc = svg::to_svg(&sym, &o).unwrap();
    assert!(doc.contains("fill-opacity=\"0.000\""), "{doc}");
    // Flattened onto white it reads.
    assert!(reads(&image.flatten([255, 255, 255]), SHORT));
}

#[test]
fn svg_has_paths_arcs_and_a_logo_image() {
    let sym = symbol(LONG, &options(None, Some(20), true));
    let mut st = style(ModuleShape::Dots, EyeShape::Circle, Some(ORANGE));
    st.logo = Some(noise_logo(0.16, 1.0, true));
    let doc = svg::to_svg(&sym, &render_options(st, 4.0, 0.0)).unwrap();
    assert!(doc.contains("<path"));
    assert!(doc.contains("A0.45 0.45 0 1 1"), "arcs for the dots");
    assert!(doc.contains(" href=\"data:image/png;base64,iVBOR"));
    assert!(doc.contains(" xlink:href=\"data:image/png;base64,iVBOR"));
    assert!(doc.contains("xmlns:xlink=\"http://www.w3.org/1999/xlink\""));
    assert!(doc.contains("clip-path"));
    assert!(doc.contains("#c83c0a"), "eye color");
    assert!(!doc.contains("crispEdges"));
}

#[test]
fn svg_transform_keeps_an_irrational_scale() {
    let sym = symbol(SHORT, &Options::default());
    for rotate in [0.0, 15.0] {
        let module_size = std::f32::consts::PI;
        let o = render_options(
            style(ModuleShape::Rounded, EyeShape::Circle, None),
            module_size,
            rotate,
        );
        let doc = svg::to_svg(&sym, &o).unwrap();
        let after = doc.split("scale(").nth(1).expect("scale");
        let scale: f32 = after.split(')').next().unwrap().parse().unwrap();
        assert!(
            (scale - module_size).abs() < 1e-5,
            "{rotate}: {scale} vs {module_size}"
        );
        assert!(after.starts_with("3.141593)"), "{after:.20}");
    }
}

#[test]
fn a_version_5_code_takes_a_small_logo() {
    let text = "https://example.com/logo-test";
    let sym = symbol(text, &options(None, Some(5), true));
    let mut st = Style::default();
    st.logo = Some(noise_logo(0.1, 0.0, false));
    let image = render::rgba(&sym, &render_options(st, 4.0, 0.0)).expect("renders");
    assert!(reads(&image, text));
}

#[test]
fn a_logo_may_cover_an_inner_alignment_pattern_but_not_the_corner_one() {
    // Version 26 has an alignment pattern in the middle of the symbol.
    let text = "https://example.com/alignment-test";
    let sym = symbol(text, &options(None, Some(26), true));
    let mut st = Style::default();
    st.logo = Some(noise_logo(0.10, 1.0, false));
    for module_size in [4.0, 3.0] {
        let o = render_options(st.clone(), module_size, 0.0);
        let image = render::rgba(&sym, &o).expect("hides the middle alignment pattern");
        assert!(reads(&image, text), "{module_size}px");
    }
    // A logo big enough to reach the bottom-right alignment pattern (or the
    // finders) is still refused, however much error correction is left.
    let mut st = Style::default();
    st.logo = Some(noise_logo(0.9, 0.0, false));
    let m = err(render::rgba(&sym, &render_options(st, 4.0, 0.0)));
    assert!(
        m.contains("larger symbol") || m.contains("too large"),
        "{m}"
    );
}

const MINIMAL_BILL: &str = "SPC\n0200\n1\nCH4431999123000889012\nS\nMax Muster\nMusterstrasse\n1\n8000\nZuerich\nCH\n\n\n\n\n\n\n\n100.00\nCHF\n\n\n\n\n\n\n\nNON\n\n\nEPD";

const TYPICAL_BILL: &str = "SPC\n0200\n1\nCH4431999123000889012\nS\nRobert Schneider AG\nRue du Lac\n1268\n2501\nBiel\nCH\n\n\n\n\n\n\n\n1949.75\nCHF\nS\nPia-Maria Rutschmann-Schnyder\nGrosse Marktgasse\n28\n9400\nRorschach\nCH\nQRR\n210000000003139471430009017\nOrder of 15 June 2020\nEPD\n//S1/10/10201409/11/200701/40/0:30\nName AV1: UV;UltraPay005;12345\nName AV2: XY;XYService;54321";

/// The Swiss cross on a bill is read back by the Tapirscan reader, in the
/// minimal and a typical bill, with every module shape and with eyes that are
/// read by it. (zxing-cpp and zbar are checked by the compatibility script;
/// `OpenCV` does not read rounded or circle eyes.)
#[test]
fn swiss_cross_bills_read_back() {
    for (name, text) in [("minimal", MINIMAL_BILL), ("typical", TYPICAL_BILL)] {
        let mut o = Options::default();
        o.variant = Some(Variant::SwissQr);
        o.swiss_cross = true;
        let sym = encode(Format::QrCode, text.as_bytes(), &o).expect("encodes");
        let version = sym.qr_info().expect("qr").version;
        assert!(version >= 10, "{name}: version {version} carries the cross");
        for (module, eye) in [
            (ModuleShape::Square, EyeShape::Square),
            (ModuleShape::Rounded, EyeShape::Rounded),
            (ModuleShape::Dots, EyeShape::Circle),
        ] {
            let mut st = style(module, eye, None);
            st.swiss_cross = true;
            for module_size in [3.0, 5.0] {
                let image = render::rgba(&sym, &render_options(st.clone(), module_size, 0.0))
                    .expect("renders");
                assert!(
                    reads(&image, text),
                    "{name} {module:?} {eye:?} {module_size}px"
                );
            }
        }
    }
}
