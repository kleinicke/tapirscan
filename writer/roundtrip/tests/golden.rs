//! Golden hashes of small renders per major effect. A pixel change in the
//! exact generator fails the matching case; if it is intended, run with
//! `GOLDEN_UPDATE=1 cargo test --features augment --test golden -- --nocapture`
//! and paste the printed table. The seed is fixed, so only code changes move
//! a hash.

use tapirscan_write::augment::{Background, Code, Damage, Effects, Occluder, Occlusion, Scene};
use tapirscan_write::{Format, Options, RenderOptions, encode_str, render, svg};

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn code(format: Format, text: &str) -> Code {
    let symbol = encode_str(format, text, &Options::default()).expect("encode");
    Code::new(symbol, 0.5, 0.5).module_size(2.0).seed(7)
}

fn qr() -> Code {
    code(Format::QrCode, "GOLDEN")
}

fn scene(code: Code, effects: Effects, background: Background, channels: usize) -> u64 {
    let sample = Scene::new(96, 96)
        .seed(11)
        .channels(channels)
        .background(background)
        .effects(effects)
        .add(code)
        .render()
        .expect("renders");
    fnv(&sample.image.data)
}

fn white() -> Background {
    Background::default()
}

fn effects(set: impl FnOnce(&mut Effects)) -> Effects {
    let mut e = Effects::default();
    set(&mut e);
    e
}

// One flat table of cases reads better than helpers split by arbitrary line count.
#[allow(clippy::too_many_lines)]
fn cases() -> Vec<(&'static str, u64)> {
    let plain = Effects::default();
    let mut out = vec![];
    let mut add = |name, hash| out.push((name, hash));

    let exact = |text: &str, format| {
        let symbol = encode_str(format, text, &Options::default()).expect("encode");
        let mut options = RenderOptions::default();
        options.module_size = Some(3.0);
        fnv(&render::gray(&symbol, &options).expect("gray").data)
    };
    add("exact_qr", exact("GOLDEN", Format::QrCode));
    add("exact_code128", exact("GOLDEN", Format::Code128));
    let symbol = encode_str(Format::QrCode, "GOLDEN", &Options::default()).expect("encode");
    let mut options = RenderOptions::default();
    options.module_size = Some(3.0);
    options.padding = tapirscan_write::Padding::uniform(5);
    add(
        "exact_padding",
        fnv(&render::gray(&symbol, &options).expect("gray").data),
    );
    options.padding = tapirscan_write::Padding::default();
    options.foreground = [200, 20, 20, 128];
    options.background = [10, 10, 200, 255];
    add(
        "exact_rgba_ink",
        fnv(&render::rgba(&symbol, &options).expect("rgba").data),
    );
    options.foreground = [0, 0, 0, 255];
    options.background = [255, 255, 255, 0];
    add(
        "exact_rgba_transparent",
        fnv(&render::rgba(&symbol, &options).expect("rgba").data),
    );
    options.background = [255, 255, 255, 255];
    options.module_mm = None;
    options.rotate = 30.0;
    add(
        "exact_rotate",
        fnv(&render::gray(&symbol, &options).expect("gray").data),
    );
    options.rotate = 0.0;
    add(
        "exact_svg",
        fnv(svg::to_svg(&symbol, &options).expect("svg").as_bytes()),
    );

    add("scene_plain", scene(qr(), plain, white(), 1));
    add("code_rotate", scene(qr().rotate(25.0), plain, white(), 1));
    add("code_tilt", scene(qr().tilt(20.0, 10.0), plain, white(), 1));
    add("code_curve", scene(qr().curve(40.0), plain, white(), 1));
    add("code_warp", scene(qr().warp(1.0), plain, white(), 1));
    add("code_crumple", scene(qr().crumple(1.0), plain, white(), 1));
    add(
        "code_mirror_invert",
        scene(qr().mirror().invert(), plain, white(), 1),
    );
    add(
        "code_print_growth",
        scene(qr().print_growth(0.3), plain, white(), 1),
    );
    add(
        "code_contrast",
        scene(qr().contrast(0.5), plain, white(), 1),
    );
    add(
        "code_damage",
        scene(
            qr().damage(0.3).damage_kind(Damage::Scratches),
            plain,
            white(),
            1,
        ),
    );
    add(
        "code_occlude",
        scene(
            qr().occlude(Occlusion::new(Occluder::Sticker, 0.5, 0.5, 1.0)),
            plain,
            white(),
            1,
        ),
    );
    add(
        "code_halftone",
        scene(qr().halftone(3.0), plain, white(), 1),
    );
    add("code_screen", scene(qr().screen(2.0), plain, white(), 1));
    add(
        "code_specular",
        scene(qr().specular(0.5, 0.0, 0.3), plain, white(), 1),
    );
    add(
        "code_side_shade",
        scene(qr().side_shade(0.4), plain, white(), 1),
    );
    add("code_grain", scene(qr().grain(0.4), plain, white(), 1));
    add(
        "code_rough_edges",
        scene(qr().rough_edges(0.5), plain, white(), 1),
    );
    add("code_fade", scene(qr().fade(0.5), plain, white(), 1));
    add(
        "code_bottle",
        scene(qr().curve(60.0).bottle([40, 90, 50]), plain, white(), 4),
    );
    add(
        "code_colors_rgba",
        scene(
            qr().colors([200, 30, 30, 140], [240, 240, 120, 200]),
            plain,
            white(),
            4,
        ),
    );
    add(
        "code_transparent_ink",
        scene(
            qr().transparent(),
            plain,
            Background::Solid([90, 140, 200, 255]),
            4,
        ),
    );
    add(
        "code_human_readable",
        scene(
            code(Format::Ean13, "4006381333931").human_readable(),
            plain,
            white(),
            1,
        ),
    );

    add(
        "bg_solid_rgba",
        scene(qr(), plain, Background::Solid([20, 120, 60, 128]), 4),
    );
    add(
        "bg_gradient_rgba",
        scene(
            qr(),
            plain,
            Background::Gradient {
                from: [255, 0, 0, 255],
                to: [0, 0, 255, 60],
                angle: 30.0,
            },
            4,
        ),
    );
    add(
        "bg_texture_rgba",
        scene(
            qr(),
            plain,
            Background::Texture {
                color: [180, 160, 120, 200],
                amount: 0.3,
            },
            4,
        ),
    );
    add(
        "bg_transparent",
        scene(qr(), plain, Background::Transparent, 4),
    );
    add("bg_clutter", scene(qr(), plain, Background::Clutter, 1));

    add(
        "fx_gradient",
        scene(qr(), effects(|e| e.gradient = 0.4), white(), 1),
    );
    add(
        "fx_vignette",
        scene(qr(), effects(|e| e.vignette = 0.5), white(), 1),
    );
    add(
        "fx_shadow",
        scene(qr(), effects(|e| e.shadow = 0.5), white(), 1),
    );
    add(
        "fx_glare",
        scene(qr(), effects(|e| e.glare.strength = 0.6), white(), 1),
    );
    add(
        "fx_defocus",
        scene(qr(), effects(|e| e.defocus = 1.5), white(), 1),
    );
    add(
        "fx_blur",
        scene(qr(), effects(|e| e.blur = 1.0), white(), 1),
    );
    add(
        "fx_motion_blur",
        scene(qr(), effects(|e| e.motion_blur = 3.0), white(), 1),
    );
    add(
        "fx_downsample",
        scene(qr(), effects(|e| e.downsample = 2.0), white(), 1),
    );
    add(
        "fx_noise",
        scene(qr(), effects(|e| e.noise = 0.1), white(), 1),
    );
    add(
        "fx_shot_noise",
        scene(qr(), effects(|e| e.shot_noise = 0.5), white(), 1),
    );
    add(
        "fx_salt_pepper",
        scene(qr(), effects(|e| e.salt_pepper = 0.02), white(), 1),
    );
    add(
        "fx_gamma",
        scene(qr(), effects(|e| e.gamma = 1.6), white(), 1),
    );
    add(
        "fx_jpeg",
        scene(qr(), effects(|e| e.jpeg_quality = 30), white(), 1),
    );
    add(
        "fx_chromatic",
        scene(qr(), effects(|e| e.chromatic = 1.0), white(), 4),
    );
    add(
        "fx_warmth_tint",
        scene(
            qr(),
            effects(|e| {
                e.warmth = 0.5;
                e.tint = 0.3;
            }),
            white(),
            4,
        ),
    );
    out
}

#[test]
fn golden_hashes() {
    let cases = cases();
    if std::env::var_os("GOLDEN_UPDATE").is_some() {
        for (name, hash) in &cases {
            let h = format!("{hash:016x}");
            println!(
                "    (\"{name}\", 0x{}_{}_{}_{}),",
                &h[..4],
                &h[4..8],
                &h[8..12],
                &h[12..]
            );
        }
        return;
    }
    let mut bad = vec![];
    for ((name, hash), (want_name, want)) in cases.iter().zip(GOLDEN.iter()) {
        assert_eq!(name, want_name, "case order changed; regenerate the table");
        if hash != want {
            bad.push(format!("{name}: {hash:#018x}, expected {want:#018x}"));
        }
    }
    assert_eq!(
        cases.len(),
        GOLDEN.len(),
        "case count changed; regenerate the table"
    );
    assert!(bad.is_empty(), "pixels changed:\n{}", bad.join("\n"));
}

const GOLDEN: &[(&str, u64)] = &[
    ("exact_qr", 0x5559_8167_5958_beb0),
    ("exact_code128", 0x54e9_4006_e33e_029f),
    ("exact_padding", 0x6860_c519_c06f_6c00),
    ("exact_rgba_ink", 0x25bc_7e85_e741_c27c),
    ("exact_rgba_transparent", 0x8a78_35ae_4dcc_4cac),
    ("exact_rotate", 0xef13_5b0b_512c_961d),
    ("exact_svg", 0x3ffd_70f3_e6d7_db83),
    ("scene_plain", 0xf3ff_989f_a2cf_c549),
    ("code_rotate", 0xebd2_3f55_140f_cf32),
    ("code_tilt", 0xfaeb_a96e_2385_e714),
    ("code_curve", 0xcd8e_2aa0_f938_3fd3),
    ("code_warp", 0x6970_9654_29e9_4b66),
    ("code_crumple", 0xf5a6_6824_9a7d_c2c4),
    ("code_mirror_invert", 0x0bea_6070_fe77_962a),
    ("code_print_growth", 0xb895_833f_fb0e_3c94),
    ("code_contrast", 0xf97a_2b71_0bd6_694f),
    ("code_damage", 0xdb30_004d_f539_5483),
    ("code_occlude", 0xd40a_cd43_1b6d_d641),
    ("code_halftone", 0x48e2_d57c_1d7c_bad8),
    ("code_screen", 0x458c_0797_471b_47a7),
    ("code_specular", 0x2f15_d0b7_18de_a4fe),
    ("code_side_shade", 0xf3ff_989f_a2cf_c549),
    ("code_grain", 0x4f86_7a34_2827_4ad3),
    ("code_rough_edges", 0xdb37_6a93_7d1b_05fb),
    ("code_fade", 0x1aed_b3fb_0375_d4ba),
    ("code_bottle", 0xc003_a81c_2218_af7d),
    ("code_colors_rgba", 0xeda6_02c2_8c08_11dd),
    ("code_transparent_ink", 0x467a_f39b_f602_b8a3),
    ("code_human_readable", 0xcbb9_b7b1_2995_2153),
    ("bg_solid_rgba", 0xd64c_8215_5263_0716),
    ("bg_gradient_rgba", 0xa53f_10e9_9592_b6d9),
    ("bg_texture_rgba", 0x3176_c9d2_9c25_7e5f),
    ("bg_transparent", 0x9f0c_150f_50e9_a85c),
    ("bg_clutter", 0x48ad_cfef_35c4_a3f3),
    ("fx_gradient", 0xe2cb_e975_665b_dc06),
    ("fx_vignette", 0xf2b8_c227_fbc3_2411),
    ("fx_shadow", 0x4e71_cfd6_7c16_9371),
    ("fx_glare", 0x2020_22dc_e8f1_eb35),
    ("fx_defocus", 0x8225_8dc1_a6fe_f450),
    ("fx_blur", 0xbeea_fefb_9d01_bc89),
    ("fx_motion_blur", 0xf016_8dc9_1736_8f5e),
    ("fx_downsample", 0xde46_9319_98ba_365c),
    ("fx_noise", 0xb526_ae5b_fdba_bbe6),
    ("fx_shot_noise", 0xa401_9e9e_529b_d731),
    ("fx_salt_pepper", 0x1b16_877e_f2a7_2c6d),
    ("fx_gamma", 0x13ee_e689_e146_6bc8),
    ("fx_jpeg", 0x39f3_a781_4906_4379),
    ("fx_chromatic", 0x46d0_6fc8_5a5d_428d),
    ("fx_warmth_tint", 0xe0ef_19ba_c17b_81ad),
];
