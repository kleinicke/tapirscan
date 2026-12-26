"""Test images: barcodes on a canvas with the distortions of a photo.

`scene` draws exactly what it is given, `random_scene` draws the open options from a
seed. Both return the text, the place and the size of every code, to test readers.

Example:
    >>> from tapirscan.write.scenes import Code, scene
    >>> photo = scene(640, 480, [Code("QRCode", "hello", at=(320, 240), tilt=(20, 0))])
    >>> photo.image.save("test.png")

"""

from __future__ import annotations

import sys
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field, fields
from numbers import Integral
from typing import TYPE_CHECKING, Any, Literal, TypedDict, cast

from tapirscan._format_registry import BarcodeFormat  # noqa: TC001 - for get_type_hints
from tapirscan._inputs import ImageInput  # noqa: TC001 - like `BarcodeFormat`.

from . import (
    Payload,
    QuietZone,
    SymbolOptions,
    WrittenImage,
    _color,
    _flag,
    _image,
    _invalid,
    _known,
    _num,
    _numbers,
    _picture,
    _print,
    _sides,
    _symbol,
    _text,
)
from ._native import run
from ._registry import WriteFormat  # noqa: TC001 - like `BarcodeFormat`.

if sys.version_info >= (3, 11):
    from typing import NotRequired
elif TYPE_CHECKING:
    from typing_extensions import NotRequired

if TYPE_CHECKING:
    from collections.abc import Callable

DamageKind = Literal[
    "mixed", "scratches", "scuffs", "voids", "blots", "dropout", "tears", "cells"
]
"""What print damage looks like.

`"mixed"`, the default, is a worn label with rare tears, and `"cells"` flips single
modules."""
OccluderKind = Literal["sticker", "tape", "finger", "dirt"]
"""What covers a code."""


class Occluder(TypedDict):
    """One thing in front of a code, placed exactly."""

    kind: OccluderKind
    """What covers the code."""
    at: tuple[float, float]
    """In shares of the symbol ((0, 0) its top left, (1, 1) its bottom right),
    each -5 to 5: sticker, tape and dirt are centred there, a finger reaches in
    from the nearest label edge with its tip there."""
    size: NotRequired[float]
    """0.1-5: size factor on its usual size (default 1)."""


class Specular(TypedDict):
    """A glossy stripe; all fields are required."""

    strength: float
    """0-1: how far the stripe washes ink out towards white."""
    position: float
    """-1 to 1: where it sits across the label, as a share of the half label
    width from the middle (-1 left edge, 1 right edge). On a flat label it is a
    straight band; on a curved label (`curve`) the same share of the surface
    angle `curve`, so the stripe runs along the bottle that far round."""
    width: float
    """0.01-2: half width where the stripe has fallen to 1/e, in the units of
    `position`."""


class Glare(TypedDict):
    """One bright spot; all fields are required."""

    strength: float
    """0-1: share of the way each pixel at the spot's centre goes to white."""
    x: float
    """0-1: centre across the canvas width (0 left edge, 1 right edge)."""
    y: float
    """0-1: centre down the canvas height (0 top edge, 1 bottom edge)."""
    radius: float
    """0.01-1: radius where the spot has fallen to 1/e of its strength, as a
    share of the canvas's shorter side."""


class Bottle(TypedDict):
    """An opaque bottle around a curved label; only `color` is required."""

    color: str
    """Opaque body color `RRGGBB`."""
    cap: NotRequired[str]
    """Cap color (default `ebebe6`)."""
    top: NotRequired[float]
    """0-3: body above the label's top edge, in label heights (default 0.4)."""
    bottom: NotRequired[float]
    """0-5: body below the label's bottom edge, in label heights (default 1.05)."""
    shoulder: NotRequired[float]
    """0.05-3: length of the shoulder to the neck (default 0.7)."""
    neck: NotRequired[float]
    """0.1-0.95: neck radius as a share of the body's (default 0.375)."""
    neck_length: NotRequired[float]
    """0-3: length of the neck (default 0.6)."""
    cap_length: NotRequired[float]
    """0.05-2: length of the cap (default 0.35)."""


@dataclass(kw_only=True)
class Code:
    """One code placed exactly in a scene; unset distortions stay off.

    Nothing is drawn at random: `scene` renders what is given. Ranges are
    inclusive; `scene` raises `WriteError` for values outside them. For codes
    whose open options are drawn from a seed, see `RandomCode` and `random_scene`.
    """

    format: WriteFormat | BarcodeFormat = field(kw_only=False)
    """Format to write."""
    data: Payload = field(kw_only=False)
    """Text (encoded as UTF-8) or bytes to encode."""
    at: tuple[float, float] | None = None
    """Centre of the label in pixels; `scene` needs it, `random_scene` places a
    code without."""
    seed: int | None = None
    """Seed of this code's texture realisations (noise, grain, warp waves,
    creases, damage marks, occluder shapes), 0 to 2**64 - 1. Unset: the scene seed
    mixed with a key of the code's format and text (identical codes are numbered),
    so adding or reordering codes never changes the others."""
    module_size: float | None = None
    """Smallest module size in pixels after distortion, above 0 to 1000 (default 3)."""
    rotate: float | None = None
    """Clockwise rotation in degrees."""
    tilt: tuple[float, float] | None = None
    """Perspective yaw and pitch in degrees, each -85 to 85."""
    distance: float | None = None
    """Camera distance in label diagonals, 0.5-100 (default 2.5); less is stronger."""
    curve: float | None = None
    """0-80: wrap around a bottle, in degrees the label's half width covers."""
    warp: float | None = None
    """0-10: smooth paper warp amplitude in modules."""
    crumple: float | None = None
    """0-5: crumpled paper, height scale of sharp folds in modules (typically 0.5-3)."""
    mirror: bool = False
    """Draw the code mirrored."""
    invert: bool = False
    """Draw the code light on dark."""
    foreground: str | None = None
    """Ink color, `RRGGBB` or `RRGGBBAA` (alpha makes the ink translucent)."""
    background: str | None = None
    """Label color (`RRGGBB` or `RRGGBBAA`), or `"transparent"` for bare ink."""
    contrast: float | None = None
    """0-1: contrast between ink and label (default 1, the colors as given)."""
    print_growth: float | None = None
    """-1 to 1: print gain (positive) or loss in modules."""
    quiet_zone: QuietZone | None = None
    """Quiet zone in modules, one whole number or `(left, right, top, bottom)`."""
    bar_height: int | None = None
    """Bar height in modules for linear codes, 1-65535."""
    human_readable: bool = False
    """Print the human-readable text; distortions apply to it too."""
    guard_bars: bool | None = None
    """Longer guard bars on EAN and UPC codes; unset means on."""
    asterisks: bool = False
    """Print Code 39 (and Code 32) text between its start and stop asterisks."""
    damage: float | None = None
    """Share (0-1) of the symbol area damaged; for `"cells"`, of cells flipped."""
    damage_kind: DamageKind | None = None
    """What the damage looks like; `"dropout"` gives thermal printhead streaks."""
    damage_mix: tuple[float, float, float, float, float, float] | None = None
    """Weights of the kinds of `"mixed"` damage, six numbers >= 0, not all zero:
    scratches, scuffs, voids, blots, dropout, tears (default 3, 2, 2.6, 1.4, 0.7,
    0.3; tears only appear with `damage` of 0.08 and more)."""
    occluders: Sequence[Occluder] | None = None
    """Exactly these occluders."""
    halftone: float | None = None
    """0-10: halftone screen period in modules (0 = solid ink)."""
    halftone_angles: tuple[float, float, float, float] | None = None
    """Screen angles in degrees of the black, cyan, magenta and yellow screens
    (default 15, 75, 0, 45)."""
    screen: float | None = None
    """0-10: shown on a display, pixel pitch in modules (0 = printed)."""
    specular: Specular | None = None
    """Glossy stripe; see `Specular`."""
    side_shade: float | None = None
    """0-1: how much the dark sides of a curved label are shaded (default 0.3)."""
    samples: int | None = None
    """1-8: samples per pixel and side for anti-aliasing (default 3)."""
    grain: float | None = None
    """0-1: paper grain, mottling and fibres of the label (needs a label)."""
    rough_edges: float | None = None
    """0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres."""
    fade: float | None = None
    """0-1: faded, uneven ink in soft patches and mottles."""
    bottle: str | Bottle | None = None
    """Opaque bottle color `RRGGBB`, or a `Bottle` with its proportions, drawn
    around the label; needs a `curve` of at least 1."""
    options: SymbolOptions = field(default_factory=SymbolOptions)
    """Encoder options (`SymbolOptions`)."""


Draw = float | Literal["auto"] | tuple[float, float]
"""An open option of a random scene: a number is used as it is; `"auto"` (the
default) draws it at the code's strength from the option's usual range; a
`(lo, hi)` pair draws uniformly from that range at any strength."""


class RandomSpecular(TypedDict, total=False):
    """A glossy stripe whose fields are `Draw` values (`"auto"` when omitted)."""

    strength: Draw
    """Strength of the stripe; see `Specular.strength`."""
    position: Draw
    """Position of the stripe; see `Specular.position`."""
    width: Draw
    """Width of the stripe; see `Specular.width`."""


@dataclass(kw_only=True)
class RandomCode(Code):
    """A code whose open options `random_scene` draws from the seed.

    Fields left unset are drawn as `"auto"` at `random` strength (each is
    only used some of the time, see `docs/GENERATING_BARCODES.md`); a number
    pins an option and a `(lo, hi)` range draws from it. The drawn values come
    back as an exact `Code` in `RandomScene`; `rotate` is never drawn.
    """

    tilt: tuple[Draw, Draw] | None = None  # type: ignore[assignment]
    """Yaw and pitch in degrees; auto: 70 % of the codes get -40 to 40 each."""
    curve: Draw | None = None  # type: ignore[assignment]
    """Auto: 30 % of the codes get 0 to 60."""
    warp: Draw | None = None  # type: ignore[assignment]
    """Auto: 30 %: 0 to 1.5."""
    crumple: Draw | None = None  # type: ignore[assignment]
    """Auto: 15 %: 0.3 to 2."""
    contrast: Draw | None = None  # type: ignore[assignment]
    """Auto: 50 %: 1 minus 0 to 0.6."""
    print_growth: Draw | None = None  # type: ignore[assignment]
    """Auto: 50 %: -0.25 to 0.25."""
    damage: Draw | None = None  # type: ignore[assignment]
    """Auto: 20 %: 0 to 0.06."""
    specular: RandomSpecular | None = None  # type: ignore[assignment]
    """Auto: 30 % get a stripe of strength 0.3 to 0.9, position -0.6 to 0.6,
    width 0.16 to 0.4; each field can be pinned or ranged."""
    occluders: Draw | Sequence[Occluder] | None = None  # type: ignore[assignment]
    """A list places exactly those occluders (nothing more is drawn); a number or
    range of 0-20 draws that many (kind `occluder_kind`); auto draws one with 15 %."""
    occluder_kind: OccluderKind | None = None
    """Kind of the drawn occluders; mixed when unset."""
    occluder_size: float | None = None
    """0.1-5: size factor of the drawn occluders (default 1)."""
    off_canvas: float | None = None
    """Share (0-1) of a randomly placed code's width and height allowed off canvas."""
    random: float | None = None
    """0-1: strength of this code's auto draws (default: the scene's); 0 draws
    nothing."""


@dataclass(frozen=True)
class CodeTruth:
    """The ground truth of one code in a scene.

    `corners` and `outline` bound the bars or modules at their nominal size; printed
    text and longer guard bars lie outside them. `margin`, `margin_p5`, `errors`,
    `contrast` and `visible` are measured on the finished image at the centre of every
    module.
    """

    format: WriteFormat
    """Format of the code."""
    text: str
    """Text a scanner should return."""
    printed: str
    """Printed line, empty without `human_readable`."""
    corners: tuple[tuple[float, float], ...]
    """Symbol corners in output pixels: top-left, top-right, bottom-right,
    bottom-left."""
    outline: tuple[tuple[float, float], ...]
    """64 points in pixels, clockwise from the top-left corner and 16 per edge; they
    follow curve, warp and crumple."""
    covered: float
    """Share (0-1) of the symbol under occluders that are at least half opaque. A linear
    code can still have a clean scan line, and `errors` 0."""
    module_size: float
    """Smallest module size in pixels after distortion."""
    element_px: float
    """Smallest bar or cell in pixels after print growth and downsampling."""
    mirrored: bool
    """Whether the code was drawn mirrored."""
    inverted: bool
    """Whether the code was drawn light on dark."""
    margin: float
    """Readability margin of the weakest intact module: 1 clean, 0 on the threshold,
    negative wrong, -1 when nothing is visible. Of a linear code, the best of five scan
    lines."""
    margin_p5: float
    """5th percentile of the readability margin."""
    errors: float
    """Share of module centres on the wrong side, damage and occlusion included."""
    contrast: float
    """Mean light minus mean dark level, in 8-bit levels."""
    visible: float
    """Share (0-1) of module centres on the canvas and facing the camera."""


@dataclass(frozen=True)
class Scene:
    """A synthetic image and the codes in it."""

    image: WrittenImage
    """The picture, gray or RGBA; its alpha is real on a transparent background."""
    codes: tuple[CodeTruth, ...]
    """Ground truth of each code in the scene."""
    decoys: tuple[tuple[tuple[float, float], ...], ...] = ()
    """Corners of each decoy patch: places where a reader should find nothing."""


class SceneEffects(TypedDict, total=False):
    """Whole-image camera and print effects; 0 or absent means off.

    Ranges are inclusive; `scene` raises `WriteError` for values outside them.
    """

    gradient: float
    """0-1: uneven illumination, a linear brightness ramp that keeps the mean."""
    gradient_angle: float
    """Direction in degrees in which the gradient gets brighter: 0 towards the
    right, 90 towards the bottom (default 0)."""
    vignette: float
    """0-1: darkening towards the corners."""
    shadow: float
    """0-1: a soft-edged shadow across part of the image."""
    shadow_angle: float
    """Direction in degrees in which the shadow lies: 0 the right side is dark,
    90 the bottom (default 0)."""
    shadow_offset: float
    """-0.5 to 0.5: the shadow's edge from the canvas centre along
    `shadow_angle`, as a share of the shorter side (default 0)."""
    shadow_softness: float
    """0.001-1: width of the shadow's edge as a share of the shorter side
    (default 0.08)."""
    glare: Glare
    """One bright spot; see `Glare`."""
    defocus: float
    """0-50: defocus blur radius in pixels."""
    blur: float
    """0-50: Gaussian blur sigma in pixels."""
    motion_blur: float
    """0-200: linear motion blur length in pixels."""
    motion_angle: float
    """Direction of the motion blur in degrees (any finite angle)."""
    downsample: float
    """0, or 1-16: resolution is divided by this factor and scaled back up."""
    noise: float
    """0-255: Gaussian sensor noise sigma in 8-bit levels."""
    shot_noise: float
    """0-100: signal-dependent noise sigma at full white in 8-bit levels."""
    salt_pepper: float
    """0-1: share of pixels hit by impulse noise, one channel with a little spread."""
    gamma: float
    """0 (off), or 0.1-10: gamma applied to the final tones (above 1 darkens)."""
    jpeg_quality: int
    """1-100, or 0 for none: JPEG-like block quantisation, 4:2:0 chroma on color."""
    chromatic: float
    """0-50: red/blue shift in pixels at the corners (color scenes only)."""
    warmth: float
    """-1 to 1: white balance warmth, red gains and blue loses 0.3 x warmth of its
    level (negative: cool; color scenes only)."""
    tint: float
    """-1 to 1: white balance tint, green gains 0.1 x tint of its level (negative:
    magenta; color scenes only)."""


class SolidBackground(TypedDict):
    """One color, `RRGGBB` or `RRGGBBAA`."""

    type: Literal["solid"]
    """Discriminator; always "solid"."""
    color: str
    """Color, `RRGGBB` or `RRGGBBAA`."""


# "from" is a keyword, so the two colors use the functional syntax.
_Gradient = TypedDict("_Gradient", {"from": str, "to": str})


class GradientBackground(_Gradient):
    """A linear blend. It needs the colors `from` and `to`, `RRGGBB` or `RRGGBBAA`."""

    type: Literal["gradient"]
    """Discriminator; always "gradient"."""
    angle: NotRequired[float]
    """Direction in degrees, 0 (default) towards the right and 90 to the bottom."""


class TextureBackground(TypedDict):
    """A color modulated by smooth noise; `amount` 0-1 is the depth."""

    type: Literal["texture"]
    """Discriminator; always "texture"."""
    color: str
    """Base color, `RRGGBB` or `RRGGBBAA`."""
    amount: NotRequired[float]
    """0-1: depth of the noise modulation."""


class ClutterBackground(TypedDict):
    """Random shapes and lines over a texture."""

    type: Literal["clutter"]
    """Discriminator; always "clutter"."""


class TransparentBackground(TypedDict):
    """No background, only a real alpha channel; the scene needs `channels=4`."""

    type: Literal["transparent"]
    """Discriminator; always "transparent"."""


class ImageBackground(TypedDict):
    """A caller-supplied image, scaled to cover the scene."""

    type: Literal["image"]
    """Discriminator; always "image"."""
    image: ImageInput
    """A path, a file, a Pillow image or an array, as for `tapirscan.scan`."""


SceneBackground = (
    SolidBackground
    | GradientBackground
    | TextureBackground
    | ClutterBackground
    | TransparentBackground
    | ImageBackground
)
"""Scene background, as in JavaScript; colors are `RRGGBB` or `RRGGBBAA`
(an alpha below `ff` needs `channels=4`)."""

_BACKGROUNDS: dict[str, frozenset[str]] = {
    "solid": frozenset({"type", "color"}),
    "gradient": frozenset({"type", "from", "to", "angle"}),
    "texture": frozenset({"type", "color", "amount"}),
    "clutter": frozenset({"type"}),
    "image": frozenset({"type", "image"}),
    "transparent": frozenset({"type"}),
}


def scene(  # noqa: PLR0913
    width: int,
    height: int,
    codes: Sequence[Code],
    *,
    seed: int = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: SceneEffects | None = None,
    decoys: int = 0,
) -> Scene:
    """Draw barcodes exactly as given, with the distortions of a photo.

    Nothing is drawn at random: the same arguments give the same image with the same
    writer library. `random_scene` draws the open options from a seed instead.

    Args:
        width: Width of the image in pixels.
        height: Height of the image in pixels.
        codes: The barcodes, each with its place `at`.
        seed: Seed of the textures (noise, grain, warp waves, creases), up to 2**64 - 1.
        channels: 1 for a gray image, also if there are colors, or 4 for RGBA, which a
            transparent background or color needs.
        background: Such as `{"type": "solid", "color": "f4f1ea"}` or, to draw on a
            photo, `{"type": "image", "image": photo}`. None means white.
        effects: Effects on the whole image, such as `{"blur": 1.2, "noise": 6}`.
        decoys: Up to this many patches (0-255) that look like barcodes but are none, as
            many as find room away from the codes.

    Raises:
        WriteError: A code can't be encoded, or a value is unknown or out of range.

    Example:
        >>> code = Code("QRCode", "hello", at=(320, 240), module_size=5, tilt=(20, 0))
        >>> photo = scene(640, 480, [code], effects={"blur": 1.2, "noise": 6})
        >>> photo.image.save("scene.png")
        >>> photo.codes[0].text
        'hello'

    """
    lines, pixels = _scene_head("scene", width, height, seed, channels, decoys)
    lines, pixels = _scene_parts(lines, pixels, background, effects, random=False)
    for code in codes:
        if isinstance(code, RandomCode):
            msg = "a RandomCode has open options; use random_scene()"
            raise _invalid(msg)
        lines += ["code", *_code(code, random=False)]
    meta, out = run(lines, pixels)
    truths = tuple(
        CodeTruth(
            format=t["format"],
            text=t["text"],
            printed=t["printed"],
            corners=tuple((float(x), float(y)) for x, y in t["corners"]),
            outline=tuple((float(x), float(y)) for x, y in t["outline"]),
            covered=t["covered"],
            module_size=t["module_size"],
            element_px=t["element_px"],
            mirrored=t["mirrored"],
            inverted=t["inverted"],
            margin=t["margin"],
            margin_p5=t["margin_p5"],
            errors=t["errors"],
            contrast=t["contrast"],
            visible=t["visible"],
        )
        for t in meta["codes"]
    )
    quads = tuple(tuple(tuple(p) for p in q) for q in meta.get("decoys", ()))
    return Scene(image=_image(meta, out), codes=truths, decoys=quads)


@dataclass(frozen=True)
class RandomScene:
    """An exact scene with everything that `random_scene` drew.

    `render`, or `scene` with the same fields, gives the same image every time and in
    every language.
    """

    width: int
    """Canvas width in pixels."""
    height: int
    """Canvas height in pixels."""
    seed: int
    """Seed the scene was drawn from."""
    channels: Literal[1, 4]
    """1 (gray) or 4 (RGBA)."""
    codes: tuple[Code, ...]
    """Every code with all its drawn options as exact values."""
    effects: SceneEffects
    """The whole-image effects, the ones you gave and the drawn ones."""
    background: SceneBackground | None = None
    """Scene background; None draws a plain white canvas."""
    decoys: int = 0
    """Number of decoy patches, places where a reader should find nothing."""

    def render(self) -> Scene:
        """Draw the scene exactly as stored."""
        return scene(
            self.width,
            self.height,
            self.codes,
            seed=self.seed,
            channels=self.channels,
            background=self.background,
            effects=self.effects,
            decoys=self.decoys,
        )


def random_scene(  # noqa: PLR0913
    width: int,
    height: int,
    codes: Sequence[RandomCode | Code],
    *,
    seed: int = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: Mapping[str, Draw | Glare] | None = None,
    random: float = 0.5,
    random_effects: float | None = None,
    decoys: int = 0,
) -> RandomScene:
    """Choose places, distortions and effects of a scene at random from a seed.

    The same arguments and writer library give the same scene in every language.
    `RandomScene.render` draws it.

    Args:
        width: As in `scene`.
        height: As in `scene`.
        codes: The barcodes. One without `at` is placed where it overlaps no other, and
            the open options of a `RandomCode` are drawn.
        seed: The seed, up to 2**64 - 1.
        channels: As in `scene`.
        background: As in `scene`.
        effects: Effects to use as given, or to draw from a range such as
            `{"blur": (0.5, 2)}`.
        random: How strong the drawn distortions of the codes are, 0 (none) to 1.
        random_effects: How strong the drawn effects are, 0 (none) to 1. None means as
            `random`.
        decoys: As in `scene`.

    Raises:
        WriteError: As in `scene`, or a code finds no place.

    Example:
        >>> codes = [RandomCode("EAN13", "400638133393"), RandomCode("QRCode", "hello")]
        >>> for seed in range(3):
        ...     drawn = random_scene(640, 480, codes, seed=seed)
        ...     drawn.render().image.save(f"scene-{seed}.png")

    """
    lines, pixels = _scene_head("random_scene", width, height, seed, channels, decoys)
    lines, pixels = _scene_parts(lines, pixels, background, effects, random=True)
    level = random if random_effects is None else random_effects
    lines.append(f"random_effects={_num(level, 'random_effects')}")
    for code in codes:
        lines += ["code", *_code(code, random=True)]
        if getattr(code, "random", None) is None:
            lines.append(f"random={_num(random, 'random')}")
    meta, _ = run(lines, pixels)
    drawn = [_drawn(code, d) for code, d in zip(codes, meta["codes"], strict=True)]
    return RandomScene(
        width=width,
        height=height,
        seed=int(meta["seed"]),
        channels=channels,
        codes=tuple(drawn),
        effects=_drawn_effects(meta["effects"]),
        background=background,
        decoys=decoys,
    )


def _scene_head(  # noqa: PLR0913, PLR0917
    op: str,
    width: int,
    height: int,
    seed: int,
    channels: int,
    decoys: int,
) -> tuple[list[str], bytes]:
    if channels not in (1, 4) or isinstance(channels, bool):
        msg = f"`channels` must be 1 or 4, got {channels!r}"
        raise _invalid(msg)
    lines = [
        f"op={op}",
        f"width={_num(width, 'width')}",
        f"height={_num(height, 'height')}",
        f"seed={_seed(seed)}",
        f"channels={channels}",
    ]
    if decoys != 0:
        lines.append(f"decoys={_num(decoys, 'decoys')}")
    return lines, b""


def _scene_parts(
    lines: list[str],
    pixels: bytes,
    background: SceneBackground | None,
    effects: Mapping[str, Any] | None,
    *,
    random: bool,
) -> tuple[list[str], bytes]:
    if background is not None:
        bg_lines, pixels = _background(background)
        lines = [*lines, *bg_lines]
    if effects is not None:
        _known(effects, SceneEffects.__optional_keys__, "effect")
        for key, value in effects.items():
            if key == "glare":
                lines.append(f"glare={_parts(value, 'glare', _GLARE)}")
            else:
                draw = _draw if random else _num
                lines.append(f"{key}={draw(value, key)}")
    return lines, pixels


def _drawn_effects(meta: Mapping[str, Any]) -> SceneEffects:
    """Convert the drawn effects JSON to `SceneEffects`."""
    out: dict[str, Any] = dict(meta)
    if "jpeg_quality" in out:
        out["jpeg_quality"] = round(out["jpeg_quality"])
    return cast("SceneEffects", out)


def _drawn(code: Code, d: Mapping[str, Any]) -> Code:
    """Put the drawn values from the library's JSON into the code."""
    base = {f.name: getattr(code, f.name) for f in fields(Code)}
    base["at"] = tuple(d["at"])
    base["seed"] = int(d["seed"])
    for key in (
        "rotate",
        "curve",
        "warp",
        "crumple",
        "contrast",
        "print_growth",
        "damage",
    ):
        base[key] = d.get(key)
    base["tilt"] = tuple(d["tilt"]) if "tilt" in d else None
    base["specular"] = d.get("specular")
    base["occluders"] = [
        {"kind": o["kind"], "at": tuple(o["at"]), "size": o["size"]}
        for o in d.get("occluders", ())
    ]
    base["bottle"] = d.get("bottle")
    return Code(**base)


def _background(bg: SceneBackground) -> tuple[list[str], bytes]:
    """Request lines and photo pixels of a scene background."""
    b: dict[str, Any] = dict(bg) if isinstance(bg, dict) else {}
    kind = b.get("type")
    if not isinstance(kind, str) or kind not in _BACKGROUNDS:
        msg = f"unknown background: {bg!r}"
        raise _invalid(msg)
    _known(b, _BACKGROUNDS[kind], "background option")
    try:
        if kind == "image":
            photo = _picture(b["image"], "background")
            return [
                "background=image",
                f"image_width={photo.width}",
                f"image_height={photo.height}",
                f"image_channels={len(photo.getbands())}",
            ], photo.tobytes()
        if kind == "solid":
            value = f"solid:{_color(b['color'], 'color')}"
        elif kind == "gradient":
            angle = _num(b.get("angle", 0), "angle")
            ends = f"{_color(b['from'], 'from')},{_color(b['to'], 'to')}"
            value = f"gradient:{ends},{angle}"
        elif kind == "texture":
            amount = _num(b.get("amount", 0.3), "amount")
            value = f"texture:{_color(b['color'], 'color')},{amount}"
        else:
            value = kind
    except KeyError as missing:
        msg = f"{kind} background needs {missing}"
        raise _invalid(msg) from None
    return [f"background={value}"], b""


_CODE_NUMBERS = (
    "module_size",
    "rotate",
    "distance",
    "bar_height",
    "halftone",
    "screen",
    "side_shade",
    "samples",
    "grain",
    "rough_edges",
    "fade",
)
# Open in a random scene: a number, "auto" or a range there, a number otherwise.
_CODE_DRAWS = ("curve", "warp", "crumple", "contrast", "print_growth", "damage")
_RANDOM_NUMBERS = ("occluder_size", "off_canvas", "random")

_U64_MAX = (1 << 64) - 1


def _seed(value: object) -> str:
    number = -1
    if isinstance(value, Integral) and not isinstance(value, bool):
        number = int(value)
    if not 0 <= number <= _U64_MAX:
        msg = f"`seed` must be a whole number from 0 to 2**64 - 1, got {value!r}"
        raise _invalid(msg)
    return str(number)


def _draw(value: object, name: str) -> str:
    """Spell an open option: a number, `"auto"` or a `(lo, hi)` range."""
    if isinstance(value, str):
        if value != "auto":
            msg = f'`{name}` must be a number, "auto" or (lo, hi), got {value!r}'
            raise _invalid(msg)
        return value
    if isinstance(value, (tuple, list)):
        if len(value) != 2:  # noqa: PLR2004
            msg = f"`{name}` takes two numbers as a range (lo, hi), got {value!r}"
            raise _invalid(msg)
        return f"{_num(value[0], name)}:{_num(value[1], name)}"
    return _num(value, name)


def _label_color(value: object, name: str) -> str:
    return "transparent" if value == "transparent" else _color(value, name)


_CODE_STRINGS: tuple[tuple[str, Callable[[object, str], str]], ...] = (
    ("foreground", _color),
    ("background", _label_color),
    ("damage_kind", _text),
)


_GLARE = ("strength", "x", "y", "radius")
_SPECULAR = ("strength", "position", "width")
_BOTTLE_KEYS = (
    ("top", "bottle_top"),
    ("bottom", "bottle_bottom"),
    ("shoulder", "shoulder"),
    ("neck", "neck"),
    ("neck_length", "neck_length"),
    ("cap_length", "cap_length"),
)


def _parts(value: Mapping[str, object], what: str, names: tuple[str, ...]) -> str:
    """Join the numbers of a mapping whose fields are all required, in order."""
    if not isinstance(value, Mapping):
        msg = f"`{what}` must be a mapping"
        raise _invalid(msg)
    _known(value, frozenset(names), f"{what} option")
    out = []
    for name in names:
        if name not in value:
            msg = f"`{what}` needs `{name}`"
            raise _invalid(msg)
        out.append(_num(value[name], name))
    return ",".join(out)


def _list(values: object, length: int, name: str) -> str:
    if not isinstance(values, (tuple, list)) or len(values) != length:
        msg = f"`{name}` takes {length} numbers"
        raise _invalid(msg)
    return _sides(values, name)


def _occluders(value: object, *, random: bool) -> list[str]:
    if value is None:
        return []
    if isinstance(value, (list, tuple)) and not (
        random and len(value) == 2 and not isinstance(value[0], Mapping)  # noqa: PLR2004
    ):
        lines = []
        for o in value:
            if not isinstance(o, Mapping):
                msg = "`occluders` takes a list of mappings"
                raise _invalid(msg)
            _known(o, frozenset({"kind", "at", "size"}), "occluder option")
            if "kind" not in o or "at" not in o:
                msg = "an occluder needs `kind` and `at`"
                raise _invalid(msg)
            x, y = o["at"]
            size = _num(o.get("size", 1), "size")
            at = _sides((x, y), "at")
            lines.append(f"occluder={_text(o['kind'], 'kind')},{at},{size}")
        if random and not lines:
            lines.append("occluders=0")
        return lines
    if not random:
        msg = "`occluders` must be a list; use random_scene() to draw them"
        raise _invalid(msg)
    return [f"occluders={_draw(value, 'occluders')}"]


def _bottle(value: object) -> list[str]:
    if value is None:
        return []
    if isinstance(value, str):
        return [f"bottle={_color(value, 'bottle')}"]
    if not isinstance(value, Mapping):
        msg = "`bottle` must be a color or a mapping"
        raise _invalid(msg)
    _known(
        value,
        frozenset({"color", "cap", *(k for k, _ in _BOTTLE_KEYS)}),
        "bottle option",
    )
    if "color" not in value:
        msg = "`bottle` needs `color`"
        raise _invalid(msg)
    lines = [f"bottle={_color(value['color'], 'color')}"]
    if "cap" in value:
        lines.append(f"cap={_color(value['cap'], 'cap')}")
    lines += [
        f"{name}={_num(value[key], key)}" for key, name in _BOTTLE_KEYS if key in value
    ]
    return lines


def _structured(code: Code, *, random: bool) -> list[str]:
    """Lines of the options that take lists or small mappings."""
    lines = []
    for key, count in (("damage_mix", 6), ("halftone_angles", 4)):
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_list(v, count, key)}")
    if code.specular is not None:
        if random:
            sp = code.specular
            _known(sp, frozenset(_SPECULAR), "specular option")
            lines.append(
                "specular=" + ",".join(_draw(sp.get(n, "auto"), n) for n in _SPECULAR)
            )
        else:
            lines.append(f"specular={_parts(code.specular, 'specular', _SPECULAR)}")
    return [*lines, *_occluders(code.occluders, random=random), *_bottle(code.bottle)]


def _placement(code: Code, *, random: bool) -> list[str]:
    lines = []
    if code.at is not None:
        lines.append(f"at={_sides(code.at, 'at')}")
    elif not random:
        msg = "a code in a scene needs `at`; random_scene() places it"
        raise _invalid(msg)
    if code.tilt is not None:
        if len(code.tilt) != 2:  # noqa: PLR2004
            msg = "`tilt` takes 2 values"
            raise _invalid(msg)
        draw = _draw if random else _num
        lines.append("tilt=" + ",".join(draw(v, "tilt") for v in code.tilt))
    return lines


def _random_only(code: Code) -> list[str]:
    """Lines of the options only the random layer knows."""
    lines = _numbers(vars(code), *_RANDOM_NUMBERS)
    if (kind := getattr(code, "occluder_kind", None)) is not None:
        lines.append(f"occluder_kind={_text(kind, 'occluder_kind')}")
    return lines


def _code(code: Code, *, random: bool) -> list[str]:
    _known(code.options, SymbolOptions.__optional_keys__)
    lines = _symbol(code.format, code.data, code.options)
    lines += _placement(code, random=random)
    lines += _structured(code, random=random)
    for key in _CODE_DRAWS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={_draw(v, key) if random else _num(v, key)}")
    lines += _numbers(vars(code), *_CODE_NUMBERS)
    if code.seed is not None:
        lines.append(f"seed={_seed(code.seed)}")
    if random:
        lines += _random_only(code)
    lines += _print(code.human_readable, code.guard_bars, code.asterisks)
    if _flag(code.mirror, "mirror"):
        lines.append("mirror=1")
    if _flag(code.invert, "invert"):
        lines.append("invert=1")
    for key, convert in _CODE_STRINGS:
        if (v := getattr(code, key)) is not None:
            lines.append(f"{key}={convert(v, key)}")
    if code.quiet_zone is not None:
        lines.append(f"quiet_zone={_sides(code.quiet_zone, 'quiet_zone')}")
    return lines


__all__ = [
    "Bottle",
    "ClutterBackground",
    "Code",
    "CodeTruth",
    "DamageKind",
    "Draw",
    "Glare",
    "GradientBackground",
    "ImageBackground",
    "Occluder",
    "OccluderKind",
    "RandomCode",
    "RandomScene",
    "RandomSpecular",
    "Scene",
    "SceneBackground",
    "SceneEffects",
    "SolidBackground",
    "Specular",
    "TextureBackground",
    "TransparentBackground",
    "random_scene",
    "scene",
]
