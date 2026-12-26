//! Augmented scenes read back with the Tapirscan reader: several codes of
//! different formats on one canvas, single effects at moderate strength, and
//! ground-truth polygons against the reader's.

// Test geometry converts between pixel indices and `f32` on images a few thousand pixels wide.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use tapirscan_write::augment::{
    Background, Code, Effects, Loose, RandomScene, Sample, Scene, random,
};
use tapirscan_write::{Format, Options, Symbol, encode};
use tapirscan_write_roundtrip::{read_formats, reader_format};

fn sym(format: Format, data: &[u8]) -> Symbol {
    encode(format, data, &Options::default()).expect("encode")
}

/// A code whose position and distortions are drawn at `random` strength.
fn loose(code: Code, random: f32) -> Loose {
    let mut l = Loose::new(code);
    l.random = random;
    l
}

/// How many truths were read with the right text, and the polygon centre error.
fn check(sample: &Sample) -> (usize, f32) {
    let formats = sample
        .codes
        .iter()
        .map(|t| tapirscan::Formats::from(reader_format(t.format)))
        .reduce(|a, b| a | b)
        .expect("codes");
    let found = read_formats(&sample.image, formats);
    let mut ok = 0;
    let mut worst = 0.0f32;
    for t in &sample.codes {
        let (cx, cy) = centre(&t.corners);
        let hit = found.iter().find(|b| {
            b.format == reader_format(t.format)
                && (b.text == t.text || t.text.starts_with(&b.text) && !b.text.is_empty())
        });
        if let Some(b) = hit {
            ok += 1;
            let pts: Vec<(f32, f32)> = b
                .polygon
                .iter()
                .map(|p| (p[0] as f32, p[1] as f32))
                .collect();
            let (bx, by) = centre(&pts);
            // A linear code's polygon covers the bar height the reader used,
            // which an occlusion cuts short: along the bars its centre only
            // has to stay in the middle half of the symbol.
            let [tl, tr, _, bl] = t.corners;
            let (ux, uy) = (tr.0 - tl.0, tr.1 - tl.1);
            let across = ((bx - cx) * ux + (by - cy) * uy) / ux.hypot(uy);
            let along = ((by - cy) * ux - (bx - cx) * uy) / ux.hypot(uy);
            let linear = matches!(t.format, Format::Ean13 | Format::Code128 | Format::Rm4scc);
            let slack = if linear {
                (bl.0 - tl.0).hypot(bl.1 - tl.1) / 4.0
            } else {
                0.0
            };
            worst = worst.max(across.hypot((along.abs() - slack).max(0.0)));
        }
    }
    (ok, worst)
}

fn centre(p: &[(f32, f32)]) -> (f32, f32) {
    let n = p.len() as f32;
    (
        p.iter().map(|c| c.0).sum::<f32>() / n,
        p.iter().map(|c| c.1).sum::<f32>() / n,
    )
}

#[test]
fn mixed_formats_on_one_canvas() {
    let mut read = 0;
    let mut total = 0;
    for seed in 0..12u64 {
        let sample = RandomScene::new(
            Scene::new(1600, 1200)
                .seed(seed)
                .background(Background::Texture {
                    color: [225, 215, 195, 255],
                    amount: 0.4,
                })
                .effects({
                    let mut o = Effects::default();
                    o.blur = 0.6;
                    o.noise = 3.0;
                    o.gradient = 0.3;
                    o.jpeg_quality = 85;
                    o
                }),
        )
        .add(loose(
            Code::new(sym(Format::Ean13, b"400638133393"), 0.0, 0.0).module_size(3.0),
            0.3,
        ))
        .add(loose(
            Code::new(sym(Format::Code128, b"Tapir-42/x"), 0.0, 0.0).module_size(3.0),
            0.3,
        ))
        .add(loose(
            Code::new(sym(Format::Rm4scc, b"SN34RD1A"), 0.0, 0.0).module_size(3.0),
            0.2,
        ))
        .render()
        .expect("render");
        let (ok, err) = check(&sample);
        read += ok;
        total += sample.codes.len();
        assert!(err < 6.0, "seed {seed}: polygon centre off by {err}");
    }
    eprintln!("mixed scene: {read}/{total} read");
    assert!(read * 10 >= total * 9, "{read}/{total}");
}

#[test]
fn each_effect_alone_stays_readable() {
    let effects = [
        ("blur", {
            let mut o = Effects::default();
            o.blur = 1.0;
            o
        }),
        ("defocus", {
            let mut o = Effects::default();
            o.defocus = 1.5;
            o
        }),
        ("motion", {
            let mut o = Effects::default();
            o.motion_blur = 3.0;
            o.motion_angle = 30.0;
            o
        }),
        ("noise", {
            let mut o = Effects::default();
            o.noise = 12.0;
            o
        }),
        ("shot", {
            let mut o = Effects::default();
            o.shot_noise = 1.0;
            o
        }),
        ("salt", {
            let mut o = Effects::default();
            o.salt_pepper = 0.01;
            o
        }),
        ("light", {
            let mut o = Effects::default();
            o.gradient = 0.6;
            o.vignette = 0.5;
            o.shadow = 0.5;
            o
        }),
        ("glare", {
            let mut o = Effects::default();
            o.glare.strength = 0.5;
            o
        }),
        ("gamma", {
            let mut o = Effects::default();
            o.gamma = 1.8;
            o
        }),
        ("down", {
            let mut o = Effects::default();
            o.downsample = 1.6;
            o
        }),
        ("jpeg", {
            let mut o = Effects::default();
            o.jpeg_quality = 40;
            o
        }),
    ];
    for (name, e) in effects {
        for (format, data) in [
            (Format::Ean13, &b"590123412345"[..]),
            (Format::Code128, b"EFFECT-07"),
        ] {
            let sample = Scene::new(720, 360)
                .seed(5)
                .add(
                    Code::new(sym(format, data), 360.0, 180.0)
                        .module_size(3.5)
                        .rotate(8.0),
                )
                .effects(e)
                .render()
                .expect("render");
            assert_eq!(check(&sample).0, 1, "{name} {format:?}");
        }
    }
}

/// One distortion applied to a code.
type Distort = fn(Code) -> Code;

#[test]
fn geometry_and_print() {
    let cases: Vec<(&str, Distort)> = vec![
        ("tilt", |c| c.tilt(30.0, 20.0)),
        ("curve", |c| c.curve(40.0)),
        ("warp", |c| c.warp(1.0)),
        ("gain", |c| c.print_growth(0.3)),
        ("loss", |c| c.print_growth(-0.3)),
        ("mirror", Code::mirror),
        ("colors", |c| {
            c.colors([20, 40, 140, 255], [250, 230, 120, 255])
                .contrast(0.6)
        }),
        ("transparent", Code::transparent),
        ("halftone", |c| c.halftone(0.75)),
        ("grain", |c| c.grain(0.6)),
        ("rough edges", |c| c.rough_edges(0.4)),
        ("fade", |c| c.fade(0.4)),
        // The knob combinations of docs/GENERATING_BARCODES.md.
        ("matte paper", |c| {
            c.colors([30, 28, 28, 255], [236, 233, 226, 255])
                .grain(0.25)
                .rough_edges(0.15)
                .print_growth(0.08)
        }),
        ("coarse paper", |c| {
            c.colors([45, 36, 28, 255], [196, 168, 128, 255])
                .grain(0.9)
                .rough_edges(0.5)
                .fade(0.25)
                .print_growth(0.15)
        }),
        ("glossy plastic", |c| {
            c.colors([8, 8, 10, 255], [250, 250, 252, 255])
                .specular(0.5, 0.2, 0.3)
                .curve(35.0)
                .warp(0.4)
        }),
        ("short quiet zone", |c| c.quiet_zone(4)),
    ];
    let mut failures = Vec::new();
    for (name, f) in &cases {
        for (format, data) in [
            (Format::Ean13, &b"400638133393"[..]),
            (Format::Code128, b"GEOM-123"),
        ] {
            let sample = Scene::new(600, 400)
                .seed(11)
                .channels(4)
                .background(Background::Texture {
                    color: [200, 200, 200, 255],
                    amount: 0.3,
                })
                .add(f(Code::new(sym(format, data), 300.0, 200.0)
                    .module_size(3.0)
                    .rotate(-12.0)))
                .render()
                .expect("render");
            if check(&sample).0 != 1 {
                failures.push(format!("{name} {format:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn transparent_background_reads() {
    let cases: [(&str, Distort); 3] = [
        ("label", |c| c),
        ("ink only", Code::transparent),
        ("bottle", |c| c.curve(40.0).transparent()),
    ];
    for (name, f) in cases {
        for (format, data) in [
            (Format::Ean13, &b"400638133393"[..]),
            (Format::QrCode, b"see-through"),
        ] {
            let sample = Scene::new(600, 400)
                .seed(2)
                .channels(4)
                .background(Background::Transparent)
                .add(f(
                    Code::new(sym(format, data), 300.0, 200.0).module_size(3.0)
                ))
                .effects({
                    let mut o = Effects::default();
                    o.blur = 0.8;
                    o.noise = 3.0;
                    o
                })
                .render()
                .expect("render");
            assert_eq!(sample.image.channels, 4);
            let mut flat = sample;
            flat.image = flat.image.flatten([255, 255, 255]);
            assert_eq!(check(&flat).0, 1, "{name} {format:?}");
        }
    }
}

#[test]
fn random_scenes_mostly_read() {
    let mut read = 0;
    let n = 30u64;
    for seed in 0..n {
        let sample = RandomScene::new(
            Scene::new(800, 800)
                .seed(seed)
                .background(if seed % 2 == 0 {
                    Background::Clutter
                } else {
                    Background::default()
                })
                .effects(Effects::random(seed, 0.5).expect("strength")),
        )
        .add(loose(
            Code::new(sym(Format::Ean13, b"978020137962"), 0.0, 0.0).module_size(3.5),
            0.5,
        ))
        .render()
        .expect("render");
        read += check(&sample).0;
    }
    eprintln!("random scenes at strength 0.5: {read}/{n}");
    assert!(read * 10 >= usize::try_from(n).unwrap() * 7, "{read}/{n}");
}

/// Read rate of random scenes by readability margin, per format: prints a
/// table and checks that a positive margin means the code reads (at least 90%
/// per format; `MaxiCode` is exempt, its bullseye needs 2-3 px per module).
/// `--nocapture` shows the table.
#[test]
fn readability_calibration() {
    let codes = [
        (Format::QrCode, &b"https://example.com/tapir?id=12345"[..]),
        (Format::DataMatrix, b"TAPIR-0042-XYZ-2026"),
        (Format::Aztec, b"Tapirs eat fruit 123"),
        (Format::Pdf417, b"PDF417 tapir 0123456789"),
        (Format::Ean13, b"400638133393"),
        (Format::Code128, b"Tapir-42/x"),
        (Format::MaxiCode, b"MAXICODE TAPIR"),
    ];
    let edges = [-1.0f32, 0.0, 0.1, 0.2, 0.3, 0.5, 0.7, 2.0];
    let per = 160u64;
    for (format, data) in codes {
        let symbol = sym(format, data);
        // [bucket] -> (read, total); also by errors share.
        let mut by_margin = vec![(0u32, 0u32); edges.len() - 1];
        let mut by_errors = [(0u32, 0u32); 5];
        let mut positive = (0u32, 0u32);
        for seed in 0..per {
            let mut rng = tapirscan_write_roundtrip::Rng::new(seed * 7919 + 13);
            let uniform = |rng: &mut tapirscan_write_roundtrip::Rng, lo: f32, hi: f32| {
                lo + (hi - lo) * (rng.next_u64() % 10_000) as f32 / 10_000.0
            };
            let module = uniform(&mut rng, 0.8, 3.5);
            let sample = Scene::new(520, 520)
                .seed(seed)
                .add(
                    Code::new(symbol.clone(), 260.0, 260.0)
                        .module_size(module)
                        .rotate(uniform(&mut rng, -45.0, 45.0))
                        .tilt(
                            uniform(&mut rng, -25.0, 25.0),
                            uniform(&mut rng, -25.0, 25.0),
                        ),
                )
                .effects({
                    let mut o = Effects::default();
                    o.blur = uniform(&mut rng, 0.0, 1.6);
                    o.noise = uniform(&mut rng, 0.0, 14.0);
                    o.jpeg_quality = if rng.next_u64().is_multiple_of(2) {
                        0
                    } else {
                        60
                    };
                    o
                })
                .render();
            let Ok(sample) = sample else { continue };
            let truth = &sample.codes[0];
            let ok = u32::from(check(&sample).0 == 1);
            let bucket = edges
                .windows(2)
                .position(|w| truth.margin < w[1])
                .unwrap_or(edges.len() - 2);
            by_margin[bucket].0 += ok;
            by_margin[bucket].1 += 1;
            if truth.margin > 0.0 {
                positive.0 += ok;
                positive.1 += 1;
            }
            let share = match truth.errors {
                x if x <= 0.0 => 0,
                x if x < 0.01 => 1,
                x if x < 0.05 => 2,
                x if x < 0.15 => 3,
                _ => 4,
            };
            by_errors[share].0 += ok;
            by_errors[share].1 += 1;
        }
        let row: Vec<String> = by_margin
            .iter()
            .zip(edges.windows(2))
            .map(|((ok, n), w)| format!("<{:.1}:{ok}/{n}", w[1]))
            .collect();
        let erow: Vec<String> = by_errors
            .iter()
            .zip(["0", "<1%", "<5%", "<15%", ">=15%"])
            .map(|((ok, n), l)| format!("{l}:{ok}/{n}"))
            .collect();
        println!("{:<11} margin {}", format.name(), row.join(" "));
        println!("{:<11} errors {}", "", erow.join(" "));
        if format != Format::MaxiCode {
            let (ok, n) = positive;
            assert!(
                n >= 40,
                "{}: only {n} scenes with margin > 0",
                format.name()
            );
            assert!(
                ok * 10 >= n * 9,
                "{}: margin > 0 read {ok}/{n}",
                format.name()
            );
        }
    }
}

#[test]
fn shine_on_a_bottle() {
    let mut read = 0;
    let mut margins = Vec::new();
    for (i, shine) in [0.0f32, 0.3, 0.6].into_iter().enumerate() {
        for seed in 0..8u64 {
            let sample = Scene::new(600, 500)
                .seed(seed)
                .channels(4)
                .add(
                    Code::new(sym(Format::QrCode, b"bottle"), 300.0, 250.0)
                        .module_size(5.0)
                        .curve(55.0)
                        .specular(shine, 0.0, 0.3),
                )
                .render()
                .expect("render");
            if i > 0 {
                read += check(&sample).0;
            }
            margins.push(sample.codes[0].margin);
        }
    }
    // A specular stripe washes out modules: the weakest margin drops.
    let mean = |s: &[f32]| s.iter().sum::<f32>() / 8.0;
    let (matte, strong) = (mean(&margins[..8]), mean(&margins[16..]));
    assert!(strong < matte - 0.2, "matte {matte}, shine 0.6 {strong}");
    assert!(read >= 14, "read {read} of 16 shiny bottles");
}

#[test]
fn decoys_read_as_nothing() {
    let mut patches = 0;
    let mut false_reads = Vec::new();
    for seed in 0..40u64 {
        let sample = Scene::new(800, 600)
            .seed(seed)
            .background(Background::Clutter)
            .decoys(6)
            .add(Code::new(sym(Format::Ean13, b"400638133393"), 400.0, 300.0).module_size(2.5))
            .render()
            .expect("render");
        patches += sample.decoys.len();
        for b in read_formats(&sample.image, tapirscan::Formats::EXTENDED) {
            if b.text != "4006381333931" {
                false_reads.push((seed, b.format, b.text));
            }
        }
    }
    assert!(patches >= 200, "only {patches} decoys placed");
    // Guarded-bar decoys are deliberate hard negatives (valid EAN layout, wrong
    // check digit); the reader occasionally misreads one as a valid code. Keep
    // that rare rather than impossible, so the decoys stay hard.
    let scenes = false_reads
        .iter()
        .map(|r| r.0)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(scenes.len() <= 2, "{false_reads:?}");
}

/// The random layer returns an exact scene: rendering it again, or the spec
/// itself, gives the same pixels, and what it drew still reads.
#[test]
fn random_layer_gives_an_exact_scene() {
    let spec = RandomScene::new(Scene::new(900, 700))
        .add(loose(
            Code::new(sym(Format::QrCode, b"drawn"), 0.0, 0.0).module_size(4.0),
            0.5,
        ))
        .add(loose(
            Code::new(sym(Format::Ean13, b"400638133393"), 0.0, 0.0).module_size(2.0),
            0.5,
        ));
    let mut read = 0;
    for seed in 0..6u64 {
        let exact = random::scene(&spec, seed).expect("resolve");
        assert_eq!(exact.seed, seed);
        assert!(exact.codes.iter().all(|c| c.seed.is_some()));
        let a = exact.render().expect("render");
        let b = exact.render().expect("render");
        assert_eq!(a.image, b.image);
        let mut with_seed = spec.clone();
        with_seed.scene = with_seed.scene.seed(seed);
        assert_eq!(with_seed.render().expect("render").image, a.image);
        read += check(&a).0;
    }
    assert!(read >= 9, "{read}/12 read");
}

/// Adding a code to a random scene leaves the draws of the others alone.
#[test]
fn inserting_a_code_keeps_the_others() {
    let qr = || {
        loose(
            Code::new(sym(Format::QrCode, b"first"), 0.0, 0.0).module_size(3.0),
            1.0,
        )
    };
    let aztec = || {
        loose(
            Code::new(sym(Format::Aztec, b"second"), 0.0, 0.0).module_size(3.0),
            1.0,
        )
    };
    for seed in 0..5u64 {
        let base = Scene::new(1200, 900).seed(seed);
        let one = RandomScene::new(base.clone()).add(qr()).resolve().unwrap();
        let two = RandomScene::new(base.clone())
            .add(qr())
            .add(aztec())
            .resolve()
            .unwrap();
        assert_eq!(one.codes[0], two.codes[0], "seed {seed}");
        // In front instead: the drawn options (not the free place) match.
        let front = RandomScene::new(base)
            .add(aztec())
            .add(qr())
            .resolve()
            .unwrap();
        let (a, b) = (&two.codes[0], &front.codes[1]);
        assert_eq!((a.seed, a.tilt, a.curve), (b.seed, b.tilt, b.curve));
        assert_eq!(a.rotate, b.rotate);
        assert_eq!(a.warp, b.warp);
        assert_eq!(a.print_growth, b.print_growth);
    }
}
