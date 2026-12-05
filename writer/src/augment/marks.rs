//! Marks on a label, in label modules so that they follow every geometric
//! distortion: print damage (scratches, scuffs, ink voids and blots, printhead
//! dropout lines, tears) and occluders in front of the code (stickers, tape,
//! fingers, dirt).

// Grid indices and counts convert between `usize` and `f32`; labels stay far
// below 2^24 modules.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::background::{color, value_noise};
use super::decoy::glyph;
use super::rng::{Rng, mix};

/// How a code's print is damaged; [`Code::damage`](super::Code::damage) sets
/// how much.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Damage {
    /// A mix of the kinds below (tears rarely), like a worn label.
    #[default]
    Mixed,
    /// Thin, long, slightly bent lines where the ink is gone.
    Scratches,
    /// Soft streaky patches where part of the ink is rubbed off.
    Scuffs,
    /// Small round spots without ink, often in clusters.
    Voids,
    /// Ink blots and short smears.
    Blots,
    /// Thin unprinted lines across the whole label along the print
    /// direction, as from failed thermal printhead elements.
    Dropout,
    /// Pieces torn off the label's corners and edges; the scene shows
    /// through.
    Tears,
    /// Independent module flips: unrealistic, but exactly the given share of
    /// modules is wrong.
    Cells,
}

impl Damage {
    /// Every kind, [`Damage::Mixed`] first.
    pub const ALL: [Self; 8] = [
        Self::Mixed,
        Self::Scratches,
        Self::Scuffs,
        Self::Voids,
        Self::Blots,
        Self::Dropout,
        Self::Tears,
        Self::Cells,
    ];

    /// Lower-case name, as the bindings spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::Scratches => "scratches",
            Self::Scuffs => "scuffs",
            Self::Voids => "voids",
            Self::Blots => "blots",
            Self::Dropout => "dropout",
            Self::Tears => "tears",
            Self::Cells => "cells",
        }
    }

    /// The kind called `name` (see [`Damage::name`]).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// What covers part of a code; [`Code::occluders`](super::Code::occluders)
/// sets how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Occluder {
    /// A mix of the kinds below.
    #[default]
    Mixed,
    /// Opaque rounded paper or plastic rectangles at an angle.
    Sticker,
    /// Translucent strips of tape across the code (codes stay readable
    /// through them).
    Tape,
    /// A shaded fingertip reaching in from an edge.
    Finger,
    /// Clusters of soft, semi-opaque dirt spots.
    Dirt,
}

impl Occluder {
    /// Every kind, [`Occluder::Mixed`] first.
    pub const ALL: [Self; 5] = [
        Self::Mixed,
        Self::Sticker,
        Self::Tape,
        Self::Finger,
        Self::Dirt,
    ];

    /// Lower-case name, as the bindings spell it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mixed => "mixed",
            Self::Sticker => "sticker",
            Self::Tape => "tape",
            Self::Finger => "finger",
            Self::Dirt => "dirt",
        }
    }

    /// The kind called `name` (see [`Occluder::name`]).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

type Point = (f32, f32);
/// (min x, min y, max x, max y) in label modules.
pub(crate) type Rect = (f32, f32, f32, f32);

/// A shape in label modules, as a signed distance (negative inside).
#[derive(Clone, Debug)]
enum Form {
    /// Segment from `a` to `b`, `half` wide on either side, round ends.
    Capsule { a: Point, b: Point, half: f32 },
    /// Ellipse with a wobbly outline.
    Blob {
        centre: Point,
        radii: (f32, f32),
        cos: f32,
        sin: f32,
        wobble: [(f32, f32); 3],
    },
    /// Rotated rectangle with round corners.
    Box {
        centre: Point,
        half: (f32, f32),
        cos: f32,
        sin: f32,
        round: f32,
    },
    /// Everything beyond a jagged line through `origin` (towards `normal`).
    Cut {
        origin: Point,
        normal: Point,
        jag: [(f32, f32, f32); 3],
    },
    /// A finger: a round tip of radius `half` at `tip`, widening by a
    /// quarter over the next `5 half` along the unit vector `dir`, `len`
    /// modules long.
    Finger {
        tip: Point,
        dir: Point,
        half: f32,
        len: f32,
    },
    /// A strip `2 half.1` wide and `2 half.0` long along (`cos`, `sin`)
    /// with straight sides; each end (+, -) is cut along a profile of
    /// amplitude, period and kind (0 straight, 1 zigzag, 2 torn).
    Strip {
        centre: Point,
        half: (f32, f32),
        cos: f32,
        sin: f32,
        ends: [(f32, f32, u8); 2],
    },
}

/// Half width of a finger `u` modules back from its tip.
#[inline]
fn finger_half(half: f32, u: f32) -> f32 {
    half * (1.0 + 0.25 * (u / (5.0 * half)).clamp(0.0, 1.0))
}

/// Offset of a strip end cut at `v` across it: `(amplitude, period, kind)`.
#[inline]
fn end_cut((amp, period, kind): (f32, f32, u8), v: f32) -> f32 {
    let t = v / period;
    match kind {
        1 => amp * (4.0 * (t - (t + 0.5).floor()).abs() - 1.0),
        2 => {
            // Irregular: two incommensurate waves and a fine fray.
            amp * (0.6 * (t * std::f32::consts::TAU).sin() + 0.3 * (t * 17.1 + 1.3).sin())
                + 0.25 * amp * (t * 47.0 + 0.7).sin()
        }
        _ => 0.0,
    }
}

impl Form {
    fn distance(&self, p: Point) -> f32 {
        match *self {
            Self::Capsule { a, b, half } => {
                let (ab, ap) = ((b.0 - a.0, b.1 - a.1), (p.0 - a.0, p.1 - a.1));
                let len2 = (ab.0 * ab.0 + ab.1 * ab.1).max(1e-9);
                let t = ((ap.0 * ab.0 + ap.1 * ab.1) / len2).clamp(0.0, 1.0);
                (ap.0 - t * ab.0).hypot(ap.1 - t * ab.1) - half
            }
            Self::Blob {
                centre,
                radii,
                cos,
                sin,
                wobble,
            } => {
                let (dx, dy) = (p.0 - centre.0, p.1 - centre.1);
                let (u, v) = (
                    (dx * cos + dy * sin) / radii.0,
                    (-dx * sin + dy * cos) / radii.1,
                );
                let r = u.hypot(v);
                let a = v.atan2(u);
                let edge = 1.0
                    + wobble
                        .iter()
                        .zip([2.0, 3.0, 5.0])
                        .map(|(&(amp, phase), k)| amp * (k * a + phase).sin())
                        .sum::<f32>();
                (r - edge) * radii.0.min(radii.1)
            }
            Self::Box {
                centre,
                half,
                cos,
                sin,
                round,
            } => {
                let (dx, dy) = (p.0 - centre.0, p.1 - centre.1);
                let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                let q = (u.abs() - half.0 + round, v.abs() - half.1 + round);
                q.0.max(0.0).hypot(q.1.max(0.0)) + q.0.max(q.1).min(0.0) - round
            }
            Self::Cut {
                origin,
                normal,
                jag,
            } => {
                let (dx, dy) = (p.0 - origin.0, p.1 - origin.1);
                let s = dx * normal.0 + dy * normal.1;
                let t = -dx * normal.1 + dy * normal.0;
                let j: f32 = jag
                    .iter()
                    .map(|&(amp, freq, phase)| amp * (freq * t + phase).sin())
                    .sum();
                j - s
            }
            Self::Finger {
                tip,
                dir,
                half,
                len,
            } => {
                let (dx, dy) = (p.0 - tip.0, p.1 - tip.1);
                let u = dx * dir.0 + dy * dir.1;
                let v = -dx * dir.1 + dy * dir.0;
                if u < 0.0 {
                    dx.hypot(dy) - half
                } else if u > len {
                    (u - len).hypot(v) - finger_half(half, len)
                } else {
                    v.abs() - finger_half(half, u)
                }
            }
            Self::Strip {
                centre,
                half,
                cos,
                sin,
                ends,
            } => {
                let (dx, dy) = (p.0 - centre.0, p.1 - centre.1);
                let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                let side = v.abs() - half.1;
                let front = u - half.0 + end_cut(ends[0], v);
                let back = -u - half.0 + end_cut(ends[1], v);
                side.max(front).max(back)
            }
        }
    }

    /// The same form moved by `d`.
    fn shifted(&self, d: Point) -> Self {
        let mv = |p: Point| (p.0 + d.0, p.1 + d.1);
        let mut f = self.clone();
        match &mut f {
            Self::Capsule { a, b, .. } => (*a, *b) = (mv(*a), mv(*b)),
            Self::Blob { centre, .. } | Self::Box { centre, .. } | Self::Strip { centre, .. } => {
                *centre = mv(*centre);
            }
            Self::Cut { origin, .. } => *origin = mv(*origin),
            Self::Finger { tip, .. } => *tip = mv(*tip),
        }
        f
    }

    fn bounds(&self, label: Rect) -> Rect {
        match *self {
            Self::Capsule { a, b, half } => (
                a.0.min(b.0) - half,
                a.1.min(b.1) - half,
                a.0.max(b.0) + half,
                a.1.max(b.1) + half,
            ),
            Self::Blob {
                centre,
                radii,
                wobble,
                ..
            } => {
                let r =
                    radii.0.max(radii.1) * (1.0 + wobble.iter().map(|w| w.0.abs()).sum::<f32>());
                (centre.0 - r, centre.1 - r, centre.0 + r, centre.1 + r)
            }
            Self::Box { centre, half, .. } => {
                let r = half.0.hypot(half.1);
                (centre.0 - r, centre.1 - r, centre.0 + r, centre.1 + r)
            }
            Self::Cut { .. } => label,
            Self::Finger {
                tip,
                dir,
                half,
                len,
            } => {
                let r = finger_half(half, len);
                let end = (tip.0 + dir.0 * len, tip.1 + dir.1 * len);
                (
                    tip.0.min(end.0) - r,
                    tip.1.min(end.1) - r,
                    tip.0.max(end.0) + r,
                    tip.1.max(end.1) + r,
                )
            }
            Self::Strip {
                centre, half, ends, ..
            } => {
                let r = (half.0 + ends[0].0.max(ends[1].0)).hypot(half.1);
                (centre.0 - r, centre.1 - r, centre.0 + r, centre.1 + r)
            }
        }
    }
}

/// Share of a soft-edged shape at signed distance `d` with an edge `soft`
/// modules wide.
#[inline]
fn coverage(d: f32, soft: f32) -> f32 {
    (0.5 - d / soft).clamp(0.0, 1.0)
}

#[inline]
fn inside(p: Point, b: &Rect) -> bool {
    p.0 >= b.0 && p.0 <= b.2 && p.1 >= b.1 && p.1 <= b.3
}

#[derive(Clone, Copy, Debug)]
enum Effect {
    /// Removes this share of the ink, in irregular streaks about `streak`
    /// modules apart across `dir` when `streak` is positive (`seed` picks
    /// them).
    Remove {
        strength: f32,
        streak: f32,
        dir: Point,
        seed: u64,
    },
    /// Adds ink.
    Add(f32),
    /// No label here at all.
    Hole,
}

/// One damage mark.
#[derive(Clone, Debug)]
pub(crate) struct Mark {
    form: Form,
    soft: f32,
    bounds: Rect,
    effect: Effect,
}

impl Mark {
    fn new(form: Form, soft: f32, effect: Effect, label: Rect) -> Self {
        let b = form.bounds(label);
        let s = soft;
        Self {
            form,
            soft,
            bounds: (b.0 - s, b.1 - s, b.2 + s, b.3 + s),
            effect,
        }
    }

    /// How strongly the mark acts at `p`, 0-1.
    fn weight(&self, p: Point) -> f32 {
        if !inside(p, &self.bounds) {
            return 0.0;
        }
        let c = coverage(self.form.distance(p), self.soft);
        match self.effect {
            Effect::Remove {
                strength,
                streak,
                dir,
                seed,
            } if streak > 0.0 => {
                // Streaks of uneven spacing, width and depth that fade along
                // the rub.
                let across = (p.0 * dir.0 + p.1 * dir.1) / streak;
                let along = (p.0 * dir.1 - p.1 * dir.0) / streak;
                let n = 0.6 * value_noise(across, 0.5, 1.0, seed)
                    + 0.4 * value_noise(across * 3.1, 0.5, 1.0, seed ^ 1);
                let fade = 0.5 + 0.5 * value_noise(across * 0.7, along, 6.0, seed ^ 2);
                c * strength * ((n - 0.3) / 0.35).clamp(0.0, 1.0) * fade
            }
            Effect::Remove { strength, .. } | Effect::Add(strength) => c * strength,
            Effect::Hole => c,
        }
    }
}

/// Ink density (0-1) and hole share (0-1) at a label point whose undamaged
/// print has ink density `ink`.
#[inline]
pub(crate) fn damage_at(marks: &[Mark], p: Point, ink: f32) -> (f32, f32) {
    let (mut ink, mut hole) = (ink, 0.0f32);
    for m in marks {
        let w = m.weight(p);
        if w <= 0.0 {
            continue;
        }
        match m.effect {
            Effect::Remove { .. } => ink *= 1.0 - w,
            Effect::Add(_) => ink += (1.0 - ink) * w,
            Effect::Hole => hole = hole.max(w),
        }
    }
    (ink, hole)
}

/// Damage marks of `kind` until they cover about `amount` of the symbol
/// area `symbol` (x, y, width, height in label modules) on a label of
/// `label` modules.
pub(crate) fn damage(
    kind: Damage,
    amount: f32,
    symbol: (f32, f32, f32, f32),
    label: (f32, f32),
    rng: &mut Rng,
) -> Vec<Mark> {
    // Damage already done, on a quarter-module grid over the symbol.
    const GRID: f32 = 4.0;
    let mut marks = Vec::new();
    if amount <= 0.0 || kind == Damage::Cells {
        return marks;
    }
    let (sx, sy, sw, sh) = symbol;
    let (gw, gh) = (
        (sw * GRID).ceil().max(1.0) as usize,
        (sh * GRID).ceil().max(1.0) as usize,
    );
    let mut done = vec![0.0f32; gw * gh];
    let mut total = 0.0f32;
    let target = amount.min(1.0) * (gw * gh) as f32;
    // Printhead lines all run one way.
    let along_x = rng.chance(0.5);
    let mut tears = 0;
    while total < target && marks.len() < 600 {
        let pick = match kind {
            Damage::Mixed => {
                let t = rng.range(0.0, 10.0);
                match t {
                    _ if t < 3.0 => Damage::Scratches,
                    _ if t < 5.0 => Damage::Scuffs,
                    _ if t < 7.6 => Damage::Voids,
                    _ if t < 9.0 => Damage::Blots,
                    // A tear is large: only in heavier damage, and only one.
                    _ if t < 9.7 || tears > 0 || amount < 0.08 => Damage::Dropout,
                    _ => Damage::Tears,
                }
            }
            k => k,
        };
        let new = make(pick, symbol, label, along_x, amount, rng);
        if pick == Damage::Tears {
            tears += 1;
        }
        for m in &new {
            let b = m.bounds;
            let i0 = (((b.0 - sx) * GRID).floor().max(0.0) as usize).min(gw);
            let i1 = (((b.2 - sx) * GRID).ceil().max(0.0) as usize).min(gw);
            let j0 = (((b.1 - sy) * GRID).floor().max(0.0) as usize).min(gh);
            let j1 = (((b.3 - sy) * GRID).ceil().max(0.0) as usize).min(gh);
            for j in j0..j1 {
                for i in i0..i1 {
                    let p = (sx + (i as f32 + 0.5) / GRID, sy + (j as f32 + 0.5) / GRID);
                    let w = m.weight(p).min(1.0);
                    let d = &mut done[j * gw + i];
                    if w > *d {
                        total += w - *d;
                        *d = w;
                    }
                }
            }
        }
        marks.extend(new);
    }
    marks
}

/// One damage feature (a scratch is several segments, voids come in clusters).
#[allow(clippy::too_many_lines)] // one arm per damage kind, each short
fn make(
    kind: Damage,
    (sx, sy, sw, sh): (f32, f32, f32, f32),
    label: (f32, f32),
    along_x: bool,
    amount: f32,
    rng: &mut Rng,
) -> Vec<Mark> {
    let whole: Rect = (0.0, 0.0, label.0, label.1);
    let (small, large) = (sw.min(sh), sw.max(sh));
    let spot = |rng: &mut Rng| (rng.range(sx, sx + sw), rng.range(sy, sy + sh));
    let wobble = |rng: &mut Rng, amp: f32| {
        std::array::from_fn(|_| (rng.range(-amp, amp), rng.range(0.0, std::f32::consts::TAU)))
    };
    match kind {
        Damage::Scratches => {
            // Mostly short, some long; some faint hairlines. Each bends
            // steadily plus a little at random and tapers at both ends.
            let mut a = spot(rng);
            let mut angle = rng.range(0.0, std::f32::consts::TAU);
            let u = rng.unit();
            let length = (0.08 + 0.8 * u * u) * large;
            let hairline = rng.chance(0.3);
            let half = if hairline {
                rng.range(0.03, 0.06)
            } else {
                rng.range(0.06, 0.22)
            };
            let strength = if hairline {
                rng.range(0.4, 0.7)
            } else {
                rng.range(0.75, 1.0)
            };
            let bend = rng.range(-0.15, 0.15);
            let n = 3 + rng.below(5);
            (0..n)
                .map(|i| {
                    angle += bend + rng.range(-0.1, 0.1);
                    let b = (
                        a.0 + angle.cos() * length / n as f32,
                        a.1 + angle.sin() * length / n as f32,
                    );
                    let taper = ((i as f32 + 0.5) / n as f32 * std::f32::consts::PI)
                        .sin()
                        .sqrt();
                    let m = Mark::new(
                        Form::Capsule {
                            a,
                            b,
                            half: half * (0.4 + 0.6 * taper),
                        },
                        0.04,
                        Effect::Remove {
                            strength: strength * rng.range(0.75, 1.0),
                            streak: 0.0,
                            seed: 0,
                            dir: (0.0, 0.0),
                        },
                        whole,
                    );
                    a = b;
                    m
                })
                .collect()
        }
        Damage::Scuffs => {
            let rx = rng.range(0.05, 0.2) * small;
            let ry = rx * rng.range(0.25, 0.6);
            let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
            let centre = spot(rng);
            vec![Mark::new(
                Form::Blob {
                    centre,
                    radii: (rx, ry),
                    cos,
                    sin,
                    wobble: wobble(rng, 0.1),
                },
                0.5 * ry,
                Effect::Remove {
                    strength: rng.range(0.4, 0.85),
                    // Streaks run along the rub.
                    seed: rng.next_u64(),
                    streak: rng.range(0.4, 1.2),
                    dir: (-sin, cos),
                },
                whole,
            )]
        }
        Damage::Voids => {
            let centre = spot(rng);
            (0..=rng.below(4))
                .map(|_| {
                    let c = (
                        centre.0 + rng.range(-2.0, 2.0),
                        centre.1 + rng.range(-2.0, 2.0),
                    );
                    let r = rng.range(0.2, 0.8);
                    let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
                    Mark::new(
                        Form::Blob {
                            centre: c,
                            radii: (r, r * rng.range(0.7, 1.0)),
                            cos,
                            sin,
                            wobble: wobble(rng, 0.15),
                        },
                        0.05,
                        Effect::Remove {
                            strength: 1.0,
                            streak: 0.0,
                            seed: 0,
                            dir: (0.0, 0.0),
                        },
                        whole,
                    )
                })
                .collect()
        }
        Damage::Blots => {
            let c = spot(rng);
            let strength = rng.range(0.85, 1.0);
            let form = if rng.chance(0.7) {
                let r = rng.range(0.4, 1.6);
                let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
                Form::Blob {
                    centre: c,
                    radii: (r, r * rng.range(0.6, 1.0)),
                    cos,
                    sin,
                    wobble: wobble(rng, 0.25),
                }
            } else {
                let angle = rng.range(0.0, std::f32::consts::TAU);
                let len = rng.range(1.0, 5.0);
                Form::Capsule {
                    a: c,
                    b: (c.0 + angle.cos() * len, c.1 + angle.sin() * len),
                    half: rng.range(0.2, 0.6),
                }
            };
            vec![Mark::new(form, 0.08, Effect::Add(strength), whole)]
        }
        Damage::Dropout => {
            let half = rng.range(0.06, 0.16);
            let (a, b) = if along_x {
                let y = rng.range(sy, sy + sh);
                ((-1.0, y), (label.0 + 1.0, y))
            } else {
                let x = rng.range(sx, sx + sw);
                ((x, -1.0), (x, label.1 + 1.0))
            };
            vec![Mark::new(
                Form::Capsule { a, b, half },
                0.03,
                Effect::Remove {
                    strength: rng.range(0.85, 1.0),
                    streak: 0.0,
                    seed: 0,
                    dir: (0.0, 0.0),
                },
                whole,
            )]
        }
        Damage::Tears => {
            let (lw, lh) = label;
            // About the requested share of the symbol in one tear, which
            // also takes some quiet zone.
            let depth = (rng.range(0.8, 1.3) * (amount.min(0.3) * sw * sh / 2.0).sqrt())
                .min(0.4 * lw.min(lh));
            let jag = [
                (
                    rng.range(0.2, 0.8),
                    rng.range(0.3, 1.0),
                    rng.range(0.0, 6.3),
                ),
                (
                    rng.range(0.1, 0.4),
                    rng.range(1.0, 2.5),
                    rng.range(0.0, 6.3),
                ),
                (
                    rng.range(0.05, 0.15),
                    rng.range(4.0, 7.0),
                    rng.range(0.0, 6.3),
                ),
            ];
            let form = if rng.chance(0.6) {
                // A corner, torn off along a jagged diagonal.
                let corner = [(0.0, 0.0), (lw, 0.0), (lw, lh), (0.0, lh)][rng.below(4)];
                let angle = rng.range(-0.4, 0.4);
                let out = (
                    if corner.0 > 0.0 { 1.0 } else { -1.0 },
                    if corner.1 > 0.0 { 1.0 } else { -1.0 },
                );
                let (s, c) = angle.sin_cos();
                let n = (
                    (out.0 * c - out.1 * s) * std::f32::consts::FRAC_1_SQRT_2,
                    (out.0 * s + out.1 * c) * std::f32::consts::FRAC_1_SQRT_2,
                );
                Form::Cut {
                    origin: (corner.0 - n.0 * depth * 1.4, corner.1 - n.1 * depth * 1.4),
                    normal: n,
                    jag,
                }
            } else {
                // A bite out of an edge.
                let centre = match rng.below(4) {
                    0 => (rng.range(0.0, lw), 0.0),
                    1 => (lw, rng.range(0.0, lh)),
                    2 => (rng.range(0.0, lw), lh),
                    _ => (0.0, rng.range(0.0, lh)),
                };
                let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
                Form::Blob {
                    centre,
                    radii: (depth * rng.range(0.8, 1.6), depth),
                    cos,
                    sin,
                    wobble: wobble(rng, 0.2),
                }
            };
            vec![Mark::new(form, 0.06, Effect::Hole, whole)]
        }
        Damage::Mixed | Damage::Cells => Vec::new(),
    }
}

/// Local axes of an occluder: `u` along (`cos`, `sin`) from `origin`, `v`
/// across.
#[derive(Clone, Copy, Debug)]
struct Frame {
    origin: Point,
    cos: f32,
    sin: f32,
}

impl Frame {
    #[inline]
    fn local(&self, p: Point) -> Point {
        let (dx, dy) = (p.0 - self.origin.0, p.1 - self.origin.1);
        (
            dx * self.cos + dy * self.sin,
            -dx * self.sin + dy * self.cos,
        )
    }
}

/// How an occluder looks inside its outline.
#[derive(Clone, Copy, Debug)]
enum Look {
    /// A soft shadow: darkens what is under it but hides nothing.
    Shadow,
    /// Skin over a round finger whose tip is at the frame origin, pointing
    /// back along `u`: shading across it, mottling, joint creases, and a
    /// nail (`nail`, `free edge` colors) when seen from the back.
    Finger {
        frame: Frame,
        half: f32,
        nail: Option<([f32; 3], [f32; 3])>,
        seed: u64,
    },
    /// Tape along the frame: denser edges, uneven sheen (`gloss` 0-1) and
    /// wrinkles across it at `(u, slant)`.
    Tape {
        frame: Frame,
        width: f32,
        gloss: f32,
        wrinkles: [(f32, f32); 3],
        seed: u64,
    },
    /// A printed sticker centred on the frame: an optional colored header
    /// `band` with a title in the sticker's color, and `rows` lines of text
    /// in `ink`.
    Sticker {
        frame: Frame,
        half: (f32, f32),
        ink: [f32; 3],
        band: Option<[f32; 3]>,
        rows: u8,
        seed: u64,
    },
    /// Blotchy density.
    Dirt { seed: u64 },
}

/// One occluder in front of or stuck on the label.
#[derive(Clone, Debug)]
pub(crate) struct Cover {
    form: Form,
    soft: f32,
    pub(crate) bounds: Rect,
    color: [f32; 3],
    opacity: f32,
    look: Look,
    /// Also drawn past the label's edge (fingers, tape, stickers).
    pub(crate) overhang: bool,
    /// Lies on the label surface and takes its lighting.
    pub(crate) on_surface: bool,
    /// A shadow: darkens what is under it but hides nothing.
    pub(crate) shadow: bool,
}

/// Whether glyph cell `(x, y)` (in cells from the top-left of a text block
/// of `rows` lines, `width` cells wide) is inked.
fn text_at(x: f32, y: f32, width: f32, rows: u8, seed: u64) -> bool {
    if x < 0.0 || y < 0.0 || x >= width {
        return false;
    }
    let (cx, cy) = (x as u64, y as u64);
    let (col, row) = (cx / 6, cy / 10);
    if row >= u64::from(rows) {
        return false;
    }
    // Ragged line ends and word gaps.
    let line = mix(seed ^ (row << 40));
    let length = width * (0.45 + 0.55 * (line >> 40) as f32 / 16_777_216.0);
    let key = mix(seed ^ (row << 40) ^ (col << 8) ^ 0x7E47);
    let (gx, gy) = ((cx % 6) as usize, (cy % 10) as usize);
    x < length && !key.is_multiple_of(5) && gx < 5 && gy < 7 && glyph(key, gx, gy)
}

/// Shaded skin of a finger, with creases and an optional nail.
#[inline]
fn finger_look(
    base: [f32; 3],
    p: Point,
    d: f32,
    frame: Frame,
    half: f32,
    nail: Option<([f32; 3], [f32; 3])>,
    seed: u64,
) -> ([f32; 3], f32) {
    let (u, v) = frame.local(p);
    let hl = finger_half(half, u.max(0.0));
    // 0 on the axis, 1 at the rim; the tip rounds off the same way.
    let r = ((d + hl) / hl).clamp(0.0, 1.0);
    let facing = (1.0 - r * r).sqrt();
    let mut shade = 0.62 + 0.38 * facing;
    // Mottled skin with a fine grain.
    shade *= 0.94 + 0.12 * value_noise(u, v, 0.4 * half, seed);
    shade *= 0.97 + 0.06 * value_noise(u, v, 0.08 * half, seed ^ 1);
    // Creases over the two joints, bowed across the finger.
    let bowed = u - 0.25 * v * v / half;
    let mut crease = 0.0f32;
    for (at, lines) in [(2.6f32, 3u8), (4.7, 2)] {
        for i in 0..lines {
            let i = f32::from(i);
            let x = (bowed - (at + 0.13 * i) * half) / (0.03 * half);
            crease = crease.max((-x * x).exp() * (1.0 - 0.3 * i));
        }
    }
    shade *= 1.0 - 0.22 * crease * facing;
    // Redder and darker towards the rim, where light scatters
    // through more skin.
    let warm = r * r;
    let mut col = [
        base[0] * (1.0 - 0.04 * warm),
        base[1] * (1.0 - 0.18 * warm),
        base[2] * (1.0 - 0.22 * warm),
    ];
    if let Some((rosy, free)) = nail {
        let du = (u - 0.15 * half) / (0.8 * half);
        let q = du.abs().powf(2.5) + (v / (0.6 * half)).abs().powf(2.5);
        if q < 1.0 {
            let edge = ((q - 0.75) / 0.25).clamp(0.0, 1.0);
            let tip = 0.5 * ((-0.65 - du) / 0.12).clamp(0.0, 1.0);
            let gloss = 0.3 * (-((v / (0.6 * half) + 0.35) / 0.2).powi(2)).exp();
            for k in 0..3 {
                let nail = col[k] + (rosy[k] - col[k]) * 0.6;
                let nail = nail + (free[k] - nail) * tip;
                col[k] = (nail * (1.0 - 0.3 * edge) + gloss * (255.0 - nail)).min(255.0);
            }
            shade = shade.max(0.85);
        }
    }
    (col.map(|v| (v * shade).min(255.0)), 1.0)
}

/// Color (straight) and density of an occluder at label point `p`, at
/// signed distance `d` from its outline.
#[inline]
fn cover_look(c: &Cover, p: Point, d: f32) -> ([f32; 3], f32) {
    match c.look {
        Look::Shadow => (c.color, 1.0),
        Look::Finger {
            frame,
            half,
            nail,
            seed,
        } => finger_look(c.color, p, d, frame, half, nail, seed),
        Look::Tape {
            frame,
            width,
            gloss,
            wrinkles,
            seed,
        } => {
            let (u, v) = frame.local(p);
            let edge = if v.abs() > 0.93 * width { 1.8 } else { 1.0 };
            // Broad patches of sheen and fine streaks along the strip.
            let sheen = value_noise(u, v, 2.5 * width, seed);
            let streak = value_noise(u * 0.1, v, 0.25 * width, seed ^ 1);
            let mut density =
                edge * (1.0 - 0.4 * gloss + gloss * (1.1 * sheen * sheen + 0.3 * streak));
            let mut shade = 1.0;
            for &(at, slant) in &wrinkles {
                let x = (u - at - slant * v) / (0.05 * width);
                let w = (-x * x).exp();
                density += 1.5 * w;
                shade += 0.06 * w;
            }
            (c.color.map(|v| (v * shade).min(255.0)), density)
        }
        Look::Sticker {
            frame,
            half,
            ink,
            band,
            rows,
            seed,
        } => {
            let (u, v) = frame.local(p);
            let (x, y) = (u + half.0, v + half.1);
            let margin = 0.12 * half.0.min(half.1);
            let band_h = if band.is_some() { 0.55 * half.1 } else { 0.0 };
            let mut col = c.color;
            if let Some(b) = band
                && y < band_h
            {
                col = b;
                let cell = 0.6 * band_h / 7.0;
                let (tx, ty) = ((x - margin) / cell, (y - 0.2 * band_h) / cell);
                if text_at(tx, ty, (2.0 * half.0 - 2.0 * margin) / cell, 1, seed ^ 0xB4) {
                    col = c.color;
                }
            }
            let cell =
                ((2.0 * half.1 - band_h - 2.0 * margin) / (f32::from(rows) * 10.0)).max(0.05);
            let (tx, ty) = ((x - margin) / cell, (y - band_h - margin) / cell);
            if text_at(tx, ty, (2.0 * half.0 - 2.0 * margin) / cell, rows, seed) {
                col = ink;
            }
            // The paper's cut edge catches less light.
            let shade = if d > -0.12 { 0.9 } else { 1.0 };
            (col.map(|v| v * shade), 1.0)
        }
        Look::Dirt { seed } => (
            c.color,
            0.55 + 0.45 * value_noise(p.0, p.1, 0.7, seed) * 2.0 - 0.45,
        ),
    }
}

/// Straight color and opacity of the occluders at label point `p`, and
/// whether all of them lie on the surface; only those that overhang count
/// outside the label. Shadows count unless `solid`.
#[inline]
pub(crate) fn cover_at(
    covers: &[Cover],
    p: Point,
    in_label: bool,
    solid: bool,
) -> Option<([f32; 3], f32, bool)> {
    let mut out: Option<([f32; 3], f32, bool)> = None;
    for c in covers {
        if (!in_label && !c.overhang) || (solid && c.shadow) || !inside(p, &c.bounds) {
            continue;
        }
        let d = c.form.distance(p);
        let cov = coverage(d, c.soft);
        if cov <= 0.0 {
            continue;
        }
        let (col, density) = cover_look(c, p, d);
        let op = (c.opacity * density * cov).clamp(0.0, 1.0);
        if op <= 0.0 {
            continue;
        }
        out = Some(match out {
            None => (col, op, c.on_surface),
            Some((bc, ba, surface)) => {
                let a = op + ba * (1.0 - op);
                (
                    std::array::from_fn(|k| (col[k] * op + bc[k] * ba * (1.0 - op)) / a),
                    a,
                    surface && c.on_surface,
                )
            }
        });
    }
    out
}

/// Skin tones for fingers, light to dark.
const SKIN: [[f32; 3]; 5] = [
    [236.0, 196.0, 168.0],
    [218.0, 164.0, 128.0],
    [184.0, 128.0, 92.0],
    [136.0, 90.0, 62.0],
    [92.0, 60.0, 44.0],
];

/// A skin tone anywhere between the light and dark ends, a little redder or
/// yellower at random.
fn skin(rng: &mut Rng) -> [f32; 3] {
    let t = rng.range(0.0, (SKIN.len() - 1) as f32);
    let i = (t as usize).min(SKIN.len() - 2);
    let f = t - i as f32;
    let (red, yellow) = (rng.range(-0.05, 0.07), rng.range(-0.05, 0.05));
    let c: [f32; 3] = std::array::from_fn(|k| SKIN[i][k] + (SKIN[i + 1][k] - SKIN[i][k]) * f);
    [
        c[0] * (1.0 + red),
        c[1] * (1.0 + yellow),
        c[2] * (1.0 - red),
    ]
    .map(|v| v.min(255.0))
}

/// Whether an occluder hides label point `p`: at least half opaque, shadows
/// aside.
#[inline]
pub(crate) fn hidden(covers: &[Cover], p: Point) -> bool {
    cover_at(covers, p, true, true).is_some_and(|c| c.1 >= 0.5)
}

/// Share (0-1) of the rectangle at `origin` of `size` modules that occluders
/// hide, sampled about four times per module.
pub(crate) fn covered(covers: &[Cover], origin: Point, size: (f32, f32)) -> f32 {
    if covers.is_empty() {
        return 0.0;
    }
    let steps = |s: f32| (4.0 * s).ceil().clamp(1.0, 256.0) as u16;
    let (nx, ny) = (steps(size.0), steps(size.1));
    let mut count = 0u32;
    for j in 0..ny {
        for i in 0..nx {
            let p = (
                origin.0 + size.0 * (f32::from(i) + 0.5) / f32::from(nx),
                origin.1 + size.1 * (f32::from(j) + 0.5) / f32::from(ny),
            );
            count += u32::from(hidden(covers, p));
        }
    }
    count as f32 / (f32::from(nx) * f32::from(ny))
}

/// The occluders of one code.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Occluders {
    pub kind: Occluder,
    pub count: usize,
    /// Factor on their usual size.
    pub size: f32,
    /// Their place in label modules; `None` picks random ones.
    pub at: Option<Point>,
}

/// The shapes of `occluders` on a label of `label` modules.
#[allow(clippy::too_many_lines)] // one arm per occluder kind, each short
pub(crate) fn covers(
    occluders: &Occluders,
    label: (f32, f32),
    channels: usize,
    rng: &mut Rng,
) -> Vec<Cover> {
    let (lw, lh) = label;
    let whole: Rect = (0.0, 0.0, lw, lh);
    let Occluders {
        kind,
        count,
        size,
        at,
    } = *occluders;
    // Sizes of the occluders follow the label's sides.
    let (small, large) = (size * lw.min(lh), size * lw.max(lh));
    let paint = |c: [f32; 3]| color(c.map(|v| v.clamp(0.0, 255.0) as u8), channels);
    let mut out = Vec::new();
    let mut push = |form: Form, soft: f32, c: [f32; 3], opacity: f32, look: Look| {
        let b = form.bounds(whole);
        out.push(Cover {
            form,
            soft,
            bounds: (b.0 - soft, b.1 - soft, b.2 + soft, b.3 + soft),
            color: c,
            opacity,
            look,
            overhang: !matches!(look, Look::Dirt { .. }),
            on_surface: !matches!(look, Look::Finger { .. }),
            shadow: matches!(look, Look::Shadow),
        });
    };
    let shade = paint([22.0, 18.0, 16.0]);
    let mut tone = None;
    for _ in 0..count {
        let pick = match kind {
            Occluder::Mixed => {
                let t = rng.range(0.0, 1.0);
                match t {
                    _ if t < 0.3 => Occluder::Sticker,
                    _ if t < 0.5 => Occluder::Tape,
                    _ if t < 0.75 => Occluder::Finger,
                    _ => Occluder::Dirt,
                }
            }
            k => k,
        };
        // Drawn even when the place is given, so that the rest stays.
        let random = (rng.range(0.0, lw), rng.range(0.0, lh));
        let centre = at.unwrap_or(random);
        match pick {
            Occluder::Sticker => {
                let half = (rng.range(0.1, 0.28) * small, rng.range(0.06, 0.18) * small);
                let (sin, cos) = rng.range(-0.5, 0.5).sin_cos();
                let round = rng.range(0.0, 0.25) * half.0.min(half.1);
                let light = rng.chance(0.6);
                let base = if light {
                    let v = rng.range(225.0, 255.0);
                    [v, v - rng.range(0.0, 12.0), v - rng.range(0.0, 30.0)]
                } else {
                    std::array::from_fn(|_| rng.range(40.0, 255.0))
                };
                let dark = base.iter().sum::<f32>() < 380.0;
                let ink = if dark {
                    [245.0, 245.0, 240.0]
                } else {
                    std::array::from_fn(|_| rng.range(10.0, 70.0))
                };
                let band = rng
                    .chance(0.5)
                    .then(|| std::array::from_fn(|_| rng.range(20.0, 220.0)));
                let form = Form::Box {
                    centre,
                    half,
                    cos,
                    sin,
                    round,
                };
                // A thin shadow along the lifted edge.
                let lift = 0.04 * half.1.min(half.0);
                push(
                    form.shifted((lift, 1.5 * lift)),
                    3.0 * lift,
                    shade,
                    0.3,
                    Look::Shadow,
                );
                push(
                    form,
                    0.06,
                    paint(base),
                    1.0,
                    Look::Sticker {
                        frame: Frame {
                            origin: centre,
                            cos,
                            sin,
                        },
                        half,
                        ink: paint(ink),
                        band: band.map(paint),
                        rows: 1 + rng.below(4) as u8,
                        seed: rng.next_u64(),
                    },
                );
            }
            Occluder::Tape => {
                let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
                let width = rng.range(0.08, 0.18) * small;
                let length = rng.range(0.35, 1.1) * large;
                let end = |rng: &mut Rng| match rng.below(3) {
                    // Scissors: straight, a little skewed.
                    0 => (rng.range(-0.3, 0.3) * width, width, 0),
                    // Dispenser teeth.
                    1 => (
                        rng.range(0.05, 0.1) * width,
                        rng.range(0.15, 0.3) * width,
                        1,
                    ),
                    // Torn by hand.
                    _ => (rng.range(0.08, 0.2) * width, rng.range(0.8, 1.6) * width, 2),
                };
                let ends = [end(rng), end(rng)];
                let (tint, opacity, gloss) = match rng.below(6) {
                    // Frosted, matte.
                    0 | 1 => ([246.0, 246.0, 243.0], rng.range(0.3, 0.42), 0.3),
                    // Brown packing tape.
                    2 => ([196.0, 150.0, 85.0], rng.range(0.35, 0.5), 0.8),
                    // Clear, glossy.
                    _ => (
                        [252.0, 249.0, 240.0 - rng.range(0.0, 25.0)],
                        rng.range(0.15, 0.3),
                        1.0,
                    ),
                };
                let mut wrinkles = [(1e9, 0.0); 3];
                for w in wrinkles.iter_mut().take(rng.below(4)) {
                    *w = (rng.range(-length, length), rng.range(-1.5, 1.5));
                }
                push(
                    Form::Strip {
                        centre,
                        half: (length, width),
                        cos,
                        sin,
                        ends,
                    },
                    0.04,
                    paint(tint),
                    opacity,
                    Look::Tape {
                        frame: Frame {
                            origin: centre,
                            cos,
                            sin,
                        },
                        width,
                        gloss,
                        wrinkles,
                        seed: rng.next_u64(),
                    },
                );
            }
            Occluder::Finger => {
                // A finger reaching in from one of the label's edges, the
                // hand far off past it.
                let random_side = rng.below(4);
                let side = at.map_or(random_side, |(x, y)| {
                    // The label edge nearest to the given tip.
                    let gaps = [y, lw - x, lh - y, x];
                    (0..4).fold(0, |a, b| if gaps[b] < gaps[a] { b } else { a })
                });
                let t = rng.range(0.15, 0.85);
                let (edge, inward) = match side {
                    0 => ((lw * t, 0.0), (0.0, 1.0)),
                    1 => ((lw, lh * t), (-1.0, 0.0)),
                    2 => ((lw * t, lh), (0.0, -1.0)),
                    _ => ((0.0, lh * t), (1.0, 0.0)),
                };
                let (s, c) = rng.range(-0.35, 0.35).sin_cos();
                let dir: Point = (inward.0 * c - inward.1 * s, inward.0 * s + inward.1 * c);
                let across = size * if side.is_multiple_of(2) { lh } else { lw };
                let half = rng.range(0.1, 0.18) * small;
                let reach = rng.range(0.1, 0.4) * across;
                // One person: every finger has the same skin.
                let tone = *tone.get_or_insert_with(|| skin(rng));
                let nail = rng.chance(0.7).then(|| {
                    let rosy = [
                        tone[0] * 1.08 + 12.0,
                        tone[1] * 1.0 + 8.0,
                        tone[2] * 1.02 + 10.0,
                    ];
                    (paint(rosy), paint([242.0, 236.0, 226.0]))
                });
                // Sometimes a second finger lies beside the first.
                let fingers = if rng.chance(0.3) { 2 } else { 1 };
                let side_step = if rng.chance(0.5) { 2.1 } else { -2.1 } * half;
                let (sx, sy) = (rng.range(0.4, 0.9), rng.range(0.4, 0.9));
                for f in 0..fingers {
                    let f = f as f32;
                    let back = f * rng.range(0.6, 1.4) * half;
                    // `depth` modules in from `from` along the finger.
                    let (from, depth) = at.map_or((edge, reach - back), |p| (p, -back));
                    let tip = (
                        from.0 + dir.0 * depth - dir.1 * side_step * f,
                        from.1 + dir.1 * depth + dir.0 * side_step * f,
                    );
                    let form = Form::Finger {
                        tip,
                        dir: (-dir.0, -dir.1),
                        half,
                        // Long enough to leave the label behind.
                        len: 3.0 * lw.max(lh) * size.max(1.0),
                    };
                    // A soft shadow on the label a little way off.
                    push(
                        form.shifted((sx * half, sy * half)),
                        1.6 * half,
                        shade,
                        0.35,
                        Look::Shadow,
                    );
                    push(
                        form,
                        0.25 * half,
                        paint(tone),
                        1.0,
                        Look::Finger {
                            frame: Frame {
                                origin: tip,
                                cos: -dir.0,
                                sin: -dir.1,
                            },
                            half,
                            nail,
                            seed: rng.next_u64(),
                        },
                    );
                }
            }
            Occluder::Dirt => {
                let v = rng.range(45.0, 120.0);
                let c = paint([v * 1.1, v * 0.95, v * 0.75]);
                let opacity = rng.range(0.5, 0.9);
                let seed = rng.next_u64();
                for _ in 0..2 + rng.below(5) {
                    let r = rng.range(0.02, 0.07) * small;
                    let c0 = (
                        centre.0 + rng.range(-0.08, 0.08) * small,
                        centre.1 + rng.range(-0.08, 0.08) * small,
                    );
                    let (sin, cos) = rng.range(0.0, std::f32::consts::PI).sin_cos();
                    let wobble = std::array::from_fn(|_| {
                        (rng.range(-0.3, 0.3), rng.range(0.0, std::f32::consts::TAU))
                    });
                    push(
                        Form::Blob {
                            centre: c0,
                            radii: (r, r * rng.range(0.5, 1.0)),
                            cos,
                            sin,
                            wobble,
                        },
                        0.3 * r,
                        c,
                        opacity,
                        Look::Dirt { seed },
                    );
                }
            }
            Occluder::Mixed => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for k in Damage::ALL {
            assert_eq!(Damage::from_name(k.name()), Some(k));
        }
        for k in Occluder::ALL {
            assert_eq!(Occluder::from_name(k.name()), Some(k));
        }
        assert_eq!(Damage::from_name("rust"), None);
    }

    #[test]
    fn shadows_darken_but_hide_nothing() {
        let label = (40.0, 40.0);
        let mut shaded = 0;
        for seed in 0..8 {
            let fingers = Occluders {
                kind: Occluder::Finger,
                count: 2,
                size: 1.0,
                at: None,
            };
            let covers = covers(&fingers, label, 3, &mut Rng::new(seed));
            assert!(covers.iter().any(|c| c.shadow));
            for j in -20..60 {
                for i in -20..60 {
                    let p = (i as f32, j as f32);
                    let all = cover_at(&covers, p, true, false);
                    if cover_at(&covers, p, true, true).is_none()
                        && let Some((_, opacity, _)) = all
                    {
                        assert!(opacity < 0.5, "a shadow alone hides {p:?}");
                        shaded += 1;
                    }
                }
            }
        }
        assert!(shaded > 0);
    }

    #[test]
    fn damage_covers_about_the_requested_share() {
        let n = 100;
        for kind in Damage::ALL {
            if kind == Damage::Cells {
                continue;
            }
            for amount in [0.03, 0.1] {
                let mut sum = 0.0;
                for seed in 0..8 {
                    let marks = damage(
                        kind,
                        amount,
                        (4.0, 4.0, 25.0, 25.0),
                        (33.0, 33.0),
                        &mut Rng::new(seed),
                    );
                    let mut hit = 0.0;
                    for j in 0..n {
                        for i in 0..n {
                            let p = (
                                4.0 + 25.0 * (i as f32 + 0.5) / n as f32,
                                4.0 + 25.0 * (j as f32 + 0.5) / n as f32,
                            );
                            let (ink, hole) = damage_at(&marks, p, 1.0);
                            let (blank, _) = damage_at(&marks, p, 0.0);
                            hit += (1.0 - ink).max(hole).max(blank);
                        }
                    }
                    let share = hit / (n * n) as f32;
                    assert!(
                        share > 0.5 * amount && share < 3.0 * amount,
                        "{kind:?} {amount} {seed}: {share}"
                    );
                    sum += share;
                }
                let mean = sum / 8.0;
                assert!(
                    mean > 0.7 * amount && mean < 1.7 * amount,
                    "{kind:?} {amount}: {mean}"
                );
            }
        }
    }
}
