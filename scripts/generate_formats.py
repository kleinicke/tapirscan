#!/usr/bin/env python3
"""Generate synchronized format, content-kind and writer declarations for every binding."""
# ruff: noqa: E501

import argparse
import difflib
import json
import re
import sys
import textwrap
from collections.abc import Iterable
from pathlib import Path
from typing import Any, cast

ROOT = Path(__file__).resolve().parents[1]
CONFIG = ROOT / "config/formats.json"
OUTPUTS = {
    ROOT / "bindings/rust/src/multiformat/formats.rs": "rust_bits",
    ROOT / "bindings/rust/src/format.rs": "rust_format",
    ROOT / "bindings/javascript/src/multiformat/format-registry.ts": "typescript",
    ROOT / "bindings/python/src/tapirscan/_format_registry.py": "python",
    ROOT / "bindings/c/include/tapirscan_formats.h": "c",
    ROOT / "bindings/cpp/include/tapirscan/format.hpp": "cpp",
    ROOT / "bindings/java/src/main/java/org/tapirscan/Format.java": "java",
    ROOT
    / "bindings/android/src/main/java/org/tapirscan/android/Format.java": "android",
    ROOT / "bindings/swift/Sources/Tapirscan/Format.swift": "swift",
    ROOT / "bindings/flutter/lib/src/format.g.dart": "dart",
}
WRITER_CONFIG = ROOT / "config/writer.json"
WRITER_OUTPUTS = {
    ROOT / "writer/src/format_registry.rs": "rust",
    ROOT / "writer/abi/src/registry.rs": "rust_abi",
    ROOT / "bindings/javascript/src/write-registry.ts": "typescript",
    ROOT / "bindings/python/src/tapirscan/write/_registry.py": "python",
}
CONTENT_CONFIG = ROOT / "config/content_kinds.json"
CONTENT_OUTPUTS = {
    ROOT / "bindings/rust/src/content_kind.rs": "rust",
    ROOT / "bindings/javascript/src/content-kind.ts": "typescript",
    ROOT / "bindings/python/src/tapirscan/_content_registry.py": "python",
    ROOT / "bindings/c/include/tapirscan_content_kinds.h": "c",
    ROOT / "bindings/cpp/include/tapirscan/content_kind.hpp": "cpp",
    ROOT / "bindings/java/src/main/java/org/tapirscan/ContentKind.java": "java",
    ROOT
    / "bindings/android/src/main/java/org/tapirscan/android/ContentKind.java": "android",
    ROOT / "bindings/swift/Sources/Tapirscan/ContentKind.swift": "swift",
}
EXPERIMENTAL = "Experimental: may change in minor releases."
PRESETS = (
    ("retail", "RETAIL", "EAN-13, UPC-A, EAN-8 and UPC-E."),
    (
        "common1D",
        "COMMON_1D",
        "Retail formats plus Code 128, Code 39 and ITF.",
    ),
    ("common", "COMMON", "Common linear formats plus QR Code and Data Matrix."),
    (
        "1D",
        "LINEAR",
        "All linear formats except the opt-in ones, including DataBar variants.",
    ),
    (
        "2D",
        "MATRIX",
        "QR Code, Data Matrix, PDF417, Aztec, MaxiCode and Micro QR.",
    ),
    (
        "gs1",
        "GS1",
        "GS1's formats, with the opt-in GS1 Composite; add DotCode by name.",
    ),
)


def validate_registry(registry: dict[str, Any]) -> None:  # noqa: C901
    """Reject ambiguous or incomplete registry values."""
    formats = registry["formats"]
    names = [item[0] for item in formats]
    variants = [item[1] for item in formats]
    bits = [item[2] for item in formats]
    if (
        not formats
        or len(set(names)) != len(formats)
        or len(set(variants)) != len(formats)
    ):
        msg = "Format names and Rust variants must be unique"
        raise ValueError(msg)
    if any(
        not isinstance(bit, int) or bit <= 0 or bit >= 2**63 or bit & (bit - 1)
        for bit in bits
    ):
        msg = "Format bits must be distinct powers of two below 2**63"
        raise ValueError(msg)
    if len(set(bits)) != len(bits):
        msg = "Format bits must be unique"
        raise ValueError(msg)
    presets = registry["presets"]
    if set(presets) != {"retail", "common1D", "common", "1D", "2D", "gs1"}:
        msg = "Format presets must match the public selector names"
        raise ValueError(msg)
    for preset, members in presets.items():
        if (
            not members
            or len(members) != len(set(members))
            or any(n not in names for n in members)
        ):
            msg = f"Invalid format preset: {preset}"
            raise ValueError(msg)
    for child, parent in [
        ("common1D", "retail"),
        ("common", "common1D"),
        ("1D", "common1D"),
    ]:
        if presets[child][: len(presets[parent])] != presets[parent]:
            msg = f"{parent} must be an ordered prefix of {child}"
            raise ValueError(msg)
    linear = set(registry["presets"]["1D"])
    matrix = set(registry["presets"]["2D"])
    opt_in = registry["optIn"]
    if len(opt_in) != len(set(opt_in)) or any(n not in names for n in opt_in):
        msg = "Invalid opt-in format list"
        raise ValueError(msg)
    linear_opt_in = registry["engineLinearOptIn"]
    frame_opt_in = registry["engineFrameOptIn"]
    if (
        any(n not in opt_in for n in linear_opt_in)
        or len(frame_opt_in) != len(set(frame_opt_in))
        or any(n not in opt_in for n in frame_opt_in)
        or set(frame_opt_in) & set(linear_opt_in)
    ):
        msg = "Engine opt-in formats must be valid and in one of the two lists"
        raise ValueError(msg)
    if (
        linear & matrix
        or (linear | matrix) & set(opt_in)
        or linear | matrix | set(opt_in) != set(names)
    ):
        msg = "1D, 2D and opt-in formats must partition every format"
        raise ValueError(msg)


def load_registry(path: Path = CONFIG) -> dict[str, Any]:
    """Load and validate the compact registry schema."""
    registry = json.loads(path.read_text())
    validate_registry(registry)
    return registry


def format_bits(registry: dict[str, Any]) -> dict[str, int]:
    """Map each format name to its native bit."""
    return {str(name): int(bit) for name, _, bit, _ in registry["formats"]}


def mask(registry: dict[str, Any], names: list[str]) -> int:
    """Combine the bits of the named formats."""
    bits = format_bits(registry)
    return sum(bits[name] for name in names)


def rust_bits_source(registry: dict[str, Any]) -> str:
    """Render the per-format bits and preset masks named by the readers."""
    presets = registry["presets"]
    # The engine reads the 1D preset plus the opt-in linear formats with their own
    # reader; opt-ins read on the whole frame stay outside the public presets.
    # The public API translates the remaining opt-in aliases before scanning.
    linear = presets["1D"] + registry["engineLinearOptIn"]
    matrix = presets["2D"] + registry["engineFrameOptIn"]
    # Variants that hosts translate before scanning appear in no engine mask, and no
    # reader names their bit.
    alias = (
        '#[allow(dead_code, reason = "Hosts translate this format before scanning.")]\n'
    )
    formats = "\n".join(
        f"/// {text}\n{'' if name in linear + matrix else alias}"
        f"pub const {constant(variant)}: u64 = {bit:_};"
        for name, variant, bit, text in registry["formats"]
    )
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.
//! Native format-mask bits and the preset masks the readers test.

{formats}

/// EAN-13, UPC-A, EAN-8 and UPC-E.
pub const RETAIL_MASK: u64 = {mask(registry, presets["retail"]):_};
/// The 2D preset plus the opt-in formats read on the frame rather than along
/// scanlines: `MicroPDF417`, the postal codes, Han Xin and GS1 Composite.
pub const MATRIX_MASK: u64 = {mask(registry, matrix):_};
/// Every linear format the engine reads: the 1D preset plus the opt-in formats
/// with their own reader.
pub const LINEAR_MASK: u64 = {mask(registry, linear):_};
"""


def rust_format_source(registry: dict[str, Any]) -> str:
    """Render the documented public Rust format enum."""
    presets = registry["presets"]
    variants = []
    names = []
    every = "".join(f"\n        Self::{item[1]}," for item in registry["formats"])
    for name, variant, bit, description in registry["formats"]:
        rename = f'    #[serde(rename = "{name}")]\n' if name != variant else ""
        variants.append(f"{rename}    /// {description}\n    {variant} = {bit:_},")
        names.append(f'            Self::{variant} => "{name}",')
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.

/// A supported barcode symbology. Discriminants are native format-mask bits.
///
/// New formats may be added in minor releases.
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, Eq, Hash, PartialEq)]
#[non_exhaustive]
#[repr(u64)]
pub enum Format {{
{chr(10).join(variants)}
}}

impl Format {{
    /// Every format in native bit order, including the opt-in formats.
    pub const ALL: &[Self] = &[{every}
    ];

    /// Stable schema name used by language adapters.
    #[must_use]
    pub const fn as_str(self) -> &'static str {{
        match self {{
{chr(10).join(names)}
        }}
    }}
}}

impl std::fmt::Display for Format {{
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
        formatter.write_str(self.as_str())
    }}
}}

pub(crate) const RETAIL_MASK: u64 = {mask(registry, presets["retail"]):_};
pub(crate) const COMMON_LINEAR_MASK: u64 = {mask(registry, presets["common1D"]):_};
pub(crate) const COMMON_MASK: u64 = {mask(registry, presets["common"]):_};
pub(crate) const LINEAR_MASK: u64 = {mask(registry, presets["1D"]):_};
pub(crate) const MATRIX_MASK: u64 = {mask(registry, presets["2D"]):_};
pub(crate) const GS1_MASK: u64 = {mask(registry, presets["gs1"]):_};
pub(crate) const ALL_FORMATS_MASK: u64 = LINEAR_MASK | MATRIX_MASK;
/// Opt-in formats: selected by name, never by `ALL`; of the presets, only `GS1` has some.
pub(crate) const OPT_IN_MASK: u64 = {mask(registry, registry["optIn"]):_};
pub(crate) const SUPPORTED_MASK: u64 = ALL_FORMATS_MASK | OPT_IN_MASK;
"""


def typescript_source(registry: dict[str, Any]) -> str:
    """Render TypeScript declarations consumed by the public resolver."""
    formats = registry["formats"]
    groups = format_groups(registry)
    bits = "\n".join(f"  {name}: {bit}," for name, _, bit, _ in formats)
    names = " | ".join(json.dumps(name) for name in groups)

    rows = []
    for group, members in groups.items():
        key = group if group.isidentifier() else json.dumps(group)
        row = f"  {key}: {json.dumps(members)},"
        if len(row) > 100:  # noqa: PLR2004 - prettier's line width.
            lines = "\n".join(f'    "{name}",' for name in members)
            row = f"  {key}: [\n{lines}\n  ],"
        rows.append(row)
    body = "\n".join(rows)
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.
import {{ freeze }} from "../freeze.js";

export const formatBits = Object.freeze({{
{bits}
}} as const);
export type Format = keyof typeof formatBits;
export type FormatGroup = {names};
/** The formats of each group. */
export const formatGroups: Readonly<Record<FormatGroup, readonly Format[]>> = freeze<
  Record<FormatGroup, Format[]>
>({{
{body}
}});
"""


def format_groups(registry: dict[str, Any]) -> dict[str, list[str]]:
    """Return the members of each group, with "all" for the 1D and 2D ones."""
    presets = cast("dict[str, list[str]]", registry["presets"])
    return {**presets, "all": presets["1D"] + presets["2D"]}


def python_source(registry: dict[str, Any]) -> str:
    """Render the Python format names, bits and groups."""
    formats = registry["formats"]
    groups = format_groups(registry)
    constants = {name: constant(variant) for name, variant, _, _ in formats}
    first_opt_in = registry["optIn"][0]

    def literal(names: Iterable[str]) -> str:
        return "\n".join(f'    "{name}",' for name in names)

    members = "\n".join(f'    {constants[name]} = "{name}"' for name in constants)
    bits = "\n".join(
        (
            "    # Opt-in: selected by name, in no group but gs1.\n"
            if name == first_opt_in
            else ""
        )
        + f'    "{name}": {bit},'
        for name, _, bit, _ in formats
    )
    tuples = "\n".join(
        f'    "{group}": (\n'
        + "".join(f"        BarcodeFormat.{constants[name]},\n" for name in names)
        + "    ),"
        for group, names in groups.items()
    )
    return f'''"""Generated by scripts/generate_formats.py from config/formats.json. Do not edit."""

from collections.abc import Mapping
from enum import Enum
from typing import Literal, TypeAlias

Format: TypeAlias = Literal[
{literal(constants)}
]
"""The name of one format."""
FormatGroup: TypeAlias = Literal[
{literal(groups)}
]
"""The name of a group in `FORMAT_GROUPS`."""


class BarcodeFormat(str, Enum):
    """The format names as an enum, each member equal to its name."""

{members}

    __str__ = str.__str__


FORMAT_BITS: dict[str, int] = {{
{bits}
}}
FORMAT_GROUPS: Mapping[FormatGroup, tuple[BarcodeFormat, ...]] = {{
{tuples}
}}
"""The formats of each group. `"common"` is the default, `"gs1"` is GS1's formats with
the opt-in GS1 Composite but without DotCode, and `"all"` is `"1D"` and `"2D"`;
`list(BarcodeFormat)` is every format, the opt-in ones too."""
'''


# Constant names which the word boundaries of the variant would spell badly.
CONSTANTS = {
    "RmQrCode": "RMQR_CODE",
    "Gs1Composite": "GS1_COMPOSITE",
    "Mailmark2D": "MAILMARK_2D",
}


def constant(variant: str) -> str:
    """Convert a Rust variant such as `QrCode` to `QR_CODE`."""
    if variant in CONSTANTS:
        return CONSTANTS[variant]
    return "".join(
        f"_{char}"
        if char.isupper() and index and variant[index - 1].islower()
        else char
        for index, char in enumerate(variant)
    ).upper()


def plain(text: str) -> str:
    """Drop Markdown code spans, for comments which are read as plain text."""
    return re.sub(r"`([^`]+)`", r"\1", text)


def preset_masks(registry: dict[str, Any]) -> list[tuple[str, int, str]]:
    """Return each named preset with its mask and description."""
    presets = registry["presets"]
    masks = [(name, mask(registry, presets[key]), text) for key, name, text in PRESETS]
    every = mask(registry, presets["1D"] + presets["2D"])
    return [*masks, ("ALL", every, "Every format except the opt-in formats.")]


def c_source(registry: dict[str, Any]) -> str:
    """Render C format bits and preset masks."""
    formats = "\n".join(
        f"#define TAPIRSCAN_FORMAT_{constant(variant)} {bit}ull /* {plain(text)} */"
        for _, variant, bit, text in registry["formats"]
    )
    presets = "\n".join(
        f"#define TAPIRSCAN_FORMATS_{name} {value}ull /* {text} */"
        for name, value, text in preset_masks(registry)
    )
    opt_in = mask(registry, registry["optIn"])
    return f"""/* Generated by scripts/generate_formats.py from config/formats.json. Do not edit. */
#ifndef TAPIRSCAN_FORMATS_H
#define TAPIRSCAN_FORMATS_H
#include <stdint.h>
{formats}

{presets}
/* Opt-in formats ({", ".join(registry["optIn"])}): selected by name, never by ALL; of the presets, only GS1 has some. */
#define TAPIRSCAN_FORMATS_OPT_IN {opt_in}ull
#endif
"""


def cpp_source(registry: dict[str, Any]) -> str:
    """Render the C++ format enum."""
    variants = "\n".join(
        f"    {variant} = TAPIRSCAN_FORMAT_{constant(variant)},"
        for _, variant, _, _ in registry["formats"]
    )
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.
#pragma once
#include <tapirscan.h>
#include <cstdint>

namespace tapirscan {{
/// A supported barcode symbology. Values are native format-mask bits.
enum class Format : std::uint64_t {{
{variants}
}};
}}  // namespace tapirscan
"""


def java_source(registry: dict[str, Any], package: str = "org.tapirscan") -> str:
    """Render the Java format enum and preset sets for a package."""
    constants = ",\n".join(
        f'    /** {javadoc(text)} */\n    {constant(variant)}({bit}L, "{name}")'
        for name, variant, bit, text in registry["formats"]
    )
    by_name = {
        str(name): constant(variant) for name, variant, _, _ in registry["formats"]
    }
    presets = []
    for key, preset, text in PRESETS:
        members = ", ".join(by_name[name] for name in registry["presets"][key])
        presets.append(
            f"    /** {text} */\n"
            f"    public static final Set<Format> {preset} =\n"
            f"        Collections.unmodifiableSet(EnumSet.of({members}));"
        )
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.
package {package};

import java.util.Collections;
import java.util.EnumSet;
import java.util.Set;

/** A supported barcode symbology. */
public enum Format {{
{constants};

{chr(10).join(presets)}
    /** Every format except the opt-in formats, which are selected by name. */
    public static final Set<Format> ALL =
        Collections.unmodifiableSet(EnumSet.of({", ".join(by_name[n] for n in registry["presets"]["1D"] + registry["presets"]["2D"])}));

    private final long bit;
    private final String schemaName;

    Format(long bit, String schemaName) {{
        this.bit = bit;
        this.schemaName = schemaName;
    }}

    /** Native format-mask bit. */
    public long bit() {{
        return bit;
    }}

    /** Stable name shared with the other language bindings, such as {{@code "QRCode"}}. */
    @Override
    public String toString() {{
        return schemaName;
    }}

    static long mask(Set<Format> formats) {{
        long mask = 0;
        for (Format format : formats) mask |= format.bit;
        return mask;
    }}

    static Format fromBit(long bit) {{
        for (Format format : values()) if (format.bit == bit) return format;
        throw new IllegalStateException("Unknown native format " + bit);
    }}
}}
"""


SWIFT_CASES = {"Upca": "upcA", "Upce": "upcE"}


def lower_camel(variant: str) -> str:
    """Convert a Rust variant such as `QrCode` to the Swift case `qrCode`."""
    return SWIFT_CASES.get(variant, variant[0].lower() + variant[1:])


SWIFT_PRESETS = {
    "RETAIL": "retail",
    "COMMON_1D": "common1D",
    "COMMON": "common",
    "LINEAR": "linear",
    "MATRIX": "matrix",
    "GS1": "gs1",
    "ALL": "all",
}


def swift_source(registry: dict[str, Any]) -> str:
    """Render the Swift `Format` enum and the `Formats` option set."""
    cases = "\n".join(
        f"    /// {text}\n    case {lower_camel(variant)} = {bit}"
        for _, variant, bit, text in registry["formats"]
    )
    names = "\n".join(
        f'        case .{lower_camel(variant)}: "{name}"'
        for name, variant, _, _ in registry["formats"]
    )
    members = "\n".join(
        f"    /// {text}\n    public static let {lower_camel(variant)} = Formats(.{lower_camel(variant)})"
        for _, variant, _, text in registry["formats"]
    )
    by_name = {
        str(name): lower_camel(variant) for name, variant, _, _ in registry["formats"]
    }
    every = registry["presets"]["1D"] + registry["presets"]["2D"]
    sets = {
        constant_name: [by_name[n] for n in registry["presets"][key]]
        for key, constant_name, _ in PRESETS
    }
    sets["ALL"] = [by_name[n] for n in every]
    texts = {constant_name: text for _, constant_name, text in PRESETS}
    texts["ALL"] = "Every format except the opt-in formats, which are selected by name."
    presets = "\n".join(
        f"    /// {texts[key]}\n"
        f"    public static let {SWIFT_PRESETS[key]}: Formats = [{', '.join('.' + m for m in sets[key])}]"
        for key in SWIFT_PRESETS
    )
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.

/// A supported barcode symbology. Raw values are native format-mask bits.
public enum Format: UInt64, CaseIterable, Sendable, CustomStringConvertible {{
{cases}

    /// Stable name shared with the other language bindings, such as `"QRCode"`.
    public var name: String {{
        switch self {{
{names}
        }}
    }}

    public var description: String {{ name }}
}}

/// A set of barcode formats. Enable only the formats you need: each 2D format
/// searches the whole image.
public struct Formats: OptionSet, Sendable {{
    public let rawValue: UInt64
    public init(rawValue: UInt64) {{ self.rawValue = rawValue }}
    public init(_ format: Format) {{ self.init(rawValue: format.rawValue) }}

{members}

{presets}
}}
"""


def dart_source(registry: dict[str, Any]) -> str:
    """Render the Dart `Format` enum, its presets and the internal bit lookups."""
    cases = ",\n".join(
        f"  /// {text}\n  {lower_camel(variant)}('{name}', {bit})"
        for name, variant, bit, text in registry["formats"]
    )
    by_name = {
        str(name): lower_camel(variant) for name, variant, _, _ in registry["formats"]
    }
    every = registry["presets"]["1D"] + registry["presets"]["2D"]
    sets = {
        constant_name: [by_name[n] for n in registry["presets"][key]]
        for key, constant_name, _ in PRESETS
    }
    sets["ALL"] = [by_name[n] for n in every]
    texts = {constant_name: text for _, constant_name, text in PRESETS}
    texts["ALL"] = "Every format except the opt-in formats, which are selected by name."
    presets = "\n\n".join(
        f"  /// {texts[key]}\n"
        f"  static const Set<Format> {SWIFT_PRESETS[key]} = {{{', '.join(sets[key])}}};"
        for key in SWIFT_PRESETS
    )
    return f"""// Generated by scripts/generate_formats.py from config/formats.json. Do not edit.
// dart format off

/// A supported barcode symbology. Enable only the formats you need: each 2D
/// format searches the whole image. New formats may be added in minor releases.
enum Format {{
{cases};

  const Format(this.id, this._bit);

  /// Stable name shared with the other language bindings, such as `'QRCode'`.
  final String id;

  final int _bit;

{presets}

  @override
  String toString() => id;
}}

/// The native mask of [formats]. Not exported.
int formatMask(Iterable<Format> formats) =>
    formats.fold(0, (mask, format) => mask | format._bit);

/// The format of a native bit. Not exported.
Format formatFromBit(int bit) => Format.values.firstWhere(
  (format) => format._bit == bit,
  orElse: () => throw StateError('Unknown native format $bit'),
);
"""


def validate_content_kinds(kinds: list[dict[str, Any]]) -> None:
    """Reject ambiguous content kinds or a gap in their native numbers."""
    if [kind["code"] for kind in kinds] != list(range(1, len(kinds) + 1)):
        msg = "Content kind codes must count up from 1"
        raise ValueError(msg)
    for key in ("name", "rust", "swift"):
        if len({kind[key] for kind in kinds}) != len(kinds):
            msg = f"Content kind {key} identifiers must be unique"
            raise ValueError(msg)


def load_content_kinds(path: Path = CONTENT_CONFIG) -> list[dict[str, Any]]:
    """Load and validate the content kinds."""
    kinds: list[dict[str, Any]] = json.loads(path.read_text())["kinds"]
    validate_content_kinds(kinds)
    return kinds


def kind_doc(kind: dict[str, Any]) -> str:
    """Return a kind's description, marked when it is experimental."""
    text = str(kind["description"])
    return f"{text} {EXPERIMENTAL}" if kind.get("experimental") else text


def experimental_names(kinds: list[dict[str, Any]]) -> str:
    """List the experimental kinds' schema names in prose."""
    names = [f"`{kind['name']}`" for kind in kinds if kind.get("experimental")]
    if not names:
        return ""
    *rest, last = names
    return f"{', '.join(rest)} and {last}" if rest else last


def rust_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the public Rust `ContentKind` enum."""
    variants = []
    for kind in kinds:
        name, variant = kind["name"], kind["rust"]
        rename = f'    #[serde(rename = "{name}")]\n' if name != variant else ""
        variants.append(
            f"    /// {kind_doc(kind)}\n{rename}    {variant} = {kind['code']},"
        )
    every = "".join(f"\n        Self::{kind['rust']}," for kind in kinds)
    names = "\n".join(
        f'            Self::{kind["rust"]} => "{kind["name"]}",' for kind in kinds
    )
    return f"""// Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit.

/// Kind of structured payload recognized in decoded text.
///
/// New kinds may be added in minor releases.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, serde::Serialize)]
#[non_exhaustive]
#[repr(u32)]
pub enum ContentKind {{
{chr(10).join(variants)}
}}

impl ContentKind {{
    /// Every kind in numeric order.
    pub const ALL: &[Self] = &[{every}
    ];

    /// Stable name shared by every binding.
    #[must_use]
    pub const fn as_str(self) -> &'static str {{
        match self {{
{names}
        }}
    }}
}}

impl std::fmt::Display for ContentKind {{
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
        formatter.write_str(self.as_str())
    }}
}}
"""


def typescript_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the TypeScript `ContentKind` union."""
    names = "\n".join(f'  | "{kind["name"]}"' for kind in kinds)
    doc = " * Kind of structured payload recognized in decoded text."
    if experimental := experimental_names(kinds):
        doc += f"\n * Experimental, so it may change in minor releases: {experimental}."
    return f"""// Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit.
/**
{doc}
 */
export type ContentKind =
{names};
"""


def python_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the Python `ContentKind` literal and its native numbers."""
    stable = [kind for kind in kinds if not kind.get("experimental")]
    experimental = [kind for kind in kinds if kind.get("experimental")]
    rows = [f'    "{kind["name"]}",' for kind in stable]
    if experimental:
        rows.append(f"    # {EXPERIMENTAL}")
        rows += [f'    "{kind["name"]}",' for kind in experimental]
    codes = "\n".join(f'    {kind["code"]}: "{kind["name"]}",' for kind in kinds)
    return f'''"""Generated by scripts/generate_formats.py from config/content_kinds.json.

Do not edit.
"""

from typing import Literal, TypeAlias

ContentKind: TypeAlias = Literal[
{chr(10).join(rows)}
]
"""What a structured text is; the value of `Content.kind`."""
CONTENT_KINDS: dict[int, ContentKind] = {{
{codes}
}}
'''


def c_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the C `tapirscan_content_kind` enum."""
    values = "\n".join(
        f"    /* {plain(kind_doc(kind))} */\n"
        f"    TAPIRSCAN_CONTENT_{constant(kind['rust'])} = {kind['code']}"
        + ("," if kind is not kinds[-1] else "")
        for kind in kinds
    )
    return f"""/* Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit. */
#ifndef TAPIRSCAN_CONTENT_KINDS_H
#define TAPIRSCAN_CONTENT_KINDS_H
/* Kind of structured content (docs/CONTENT.md). */
typedef enum tapirscan_content_kind {{
{values}
}} tapirscan_content_kind;
#endif
"""


def cpp_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the C++ `ContentKind` enum."""
    values = "\n".join(
        f"    /// {kind_doc(kind)}\n    {kind['rust']} = TAPIRSCAN_CONTENT_{constant(kind['rust'])},"
        for kind in kinds
    )
    return f"""// Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit.
#pragma once
#include <tapirscan.h>
#include <cstdint>

namespace tapirscan {{
/// Kind of structured payload recognized by `parse_content`.
enum class ContentKind : std::uint32_t {{
{values}
}};
}}  // namespace tapirscan
"""


def javadoc(text: str) -> str:
    """Convert Markdown code spans to Javadoc."""
    return re.sub(r"`([^`]+)`", r"{@code \1}", text)


def java_content_source(
    kinds: list[dict[str, Any]], package: str = "org.tapirscan"
) -> str:
    """Render the Java `ContentKind` enum for a package."""
    constants = ",\n".join(
        f"    /** {javadoc(kind_doc(kind))} */\n"
        f'    {constant(kind["rust"])}({kind["code"]}, "{kind["name"]}")'
        for kind in kinds
    )
    # The FFM binding reads native numbers; the JNI binding receives names.
    parameter, test = (
        ("int code", "kind.code == code")
        if package == "org.tapirscan"
        else ("String name", "kind.schemaName.equals(name)")
    )
    argument = parameter.split()[1]
    return f"""// Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit.
package {package};

/** Kind of structured payload recognized by {{@link Tapirscan#parseContent}}. */
public enum ContentKind {{
{constants};

    private final int code;
    private final String schemaName;

    ContentKind(int code, String schemaName) {{
        this.code = code;
        this.schemaName = schemaName;
    }}

    /** Native {{@code tapirscan_content_kind}} value. */
    public int code() {{
        return code;
    }}

    /** Stable name shared with the other language bindings, such as {{@code "WiFi"}}. */
    @Override
    public String toString() {{
        return schemaName;
    }}

    static ContentKind of({parameter}) {{
        for (ContentKind kind : values()) if ({test}) return kind;
        throw new IllegalStateException("Unknown native content kind " + {argument});
    }}
}}
"""


def swift_content_source(kinds: list[dict[str, Any]]) -> str:
    """Render the Swift `ContentKind` enum."""
    cases = "\n".join(
        f"    /// {kind_doc(kind)}\n    case {kind['swift']} = {kind['code']}"
        for kind in kinds
    )
    names = "\n".join(
        f'        case .{kind["swift"]}: "{kind["name"]}"' for kind in kinds
    )
    return f"""// Generated by scripts/generate_formats.py from config/content_kinds.json. Do not edit.

/// Kind of structured payload recognized by `parseContent`.
public enum ContentKind: UInt32, CaseIterable, Sendable, CustomStringConvertible {{
{cases}

    /// Stable name shared with the other bindings, such as `"WiFi"`.
    public var name: String {{
        switch self {{
{names}
        }}
    }}

    public var description: String {{ name }}
}}
"""


def generated_sources(
    registry: dict[str, Any], kinds: list[dict[str, Any]]
) -> dict[Path, str]:
    """Return every generated path and its deterministic contents."""
    renderers = {
        "rust_bits": rust_bits_source,
        "rust_format": rust_format_source,
        "typescript": typescript_source,
        "python": python_source,
        "c": c_source,
        "cpp": cpp_source,
        "java": java_source,
        "android": lambda r: java_source(r, "org.tapirscan.android"),
        "swift": swift_source,
        "dart": dart_source,
    }
    content_renderers = {
        "rust": rust_content_source,
        "typescript": typescript_content_source,
        "python": python_content_source,
        "c": c_content_source,
        "cpp": cpp_content_source,
        "java": java_content_source,
        "android": lambda k: java_content_source(k, "org.tapirscan.android"),
        "swift": swift_content_source,
    }
    sources = {path: renderers[kind](registry) for path, kind in OUTPUTS.items()}
    for path, kind in CONTENT_OUTPUTS.items():
        sources[path] = content_renderers[kind](kinds)
    return sources


def load_writer_registry(
    registry: dict[str, Any], path: Path = WRITER_CONFIG
) -> dict[str, Any]:
    """Load the writer's formats, ABI version and error codes.

    Every reader format is written unless listed in ``notWritten``; a format
    the reader does not read names its Rust variant as a third element.
    """
    writer: dict[str, Any] = json.loads(path.read_text())
    variants = {name: variant for name, variant, _, _ in registry["formats"]}
    formats = []
    for entry in writer["formats"]:
        name, description, *own = entry
        if name in variants and own:
            msg = f"Writer format {name} is a reader format; drop its variant"
            raise ValueError(msg)
        if name not in variants and len(own) != 1:
            msg = f"Writer-only format {name} needs its Rust variant"
            raise ValueError(msg)
        formats.append((name, variants.get(name) or own[0], description))
    names = [name for name, _, _ in formats]
    expected = set(variants) - set(writer["notWritten"])
    if len(set(names)) != len(names) or not expected <= set(names):
        msg = "config/writer.json must list every reader format not in notWritten, once"
        raise ValueError(msg)
    if set(writer["notWritten"]) & set(names):
        msg = "config/writer.json lists a notWritten format"
        raise ValueError(msg)
    codes = [code for code, _ in writer["errorCodes"]]
    if len(set(codes)) != len(codes) or not all(
        re.fullmatch("[a-z_]+", code) for code in codes
    ):
        msg = "Writer error codes must be unique snake_case names"
        raise ValueError(msg)
    return {
        "abi": int(writer["abiVersion"]),
        "formats": formats,
        "errors": [tuple(item) for item in writer["errorCodes"]],
    }


WRITER_HEADER = (
    "Generated by scripts/generate_formats.py from config/writer.json. Do not edit."
)


def rust_writer_source(writer: dict[str, Any]) -> str:
    """Render the writer's `Format` enum, its list and its names."""
    variants = "\n".join(
        f"    /// {description}\n    {variant},"
        for _, variant, description in writer["formats"]
    )
    every = "".join(
        f"\n        Self::{variant}," for _, variant, _ in writer["formats"]
    )
    names = "\n".join(
        f'            Self::{variant} => "{name}",'
        for name, variant, _ in writer["formats"]
    )
    return f"""// {WRITER_HEADER}

/// Barcode formats, named as in the Tapirscan reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Format {{
{variants}
}}

impl Format {{
    /// Every format the writer encodes.
    pub const ALL: &'static [Self] = &[{every}
    ];

    /// The reader's canonical name, such as `"EAN13"` or `"QRCode"`.
    #[must_use]
    pub const fn name(self) -> &'static str {{
        match self {{
{names}
        }}
    }}
}}
"""


def rust_writer_abi_source(writer: dict[str, Any]) -> str:
    """Render the writer ABI version and its error codes."""
    codes = "\n".join(
        f'    // {description}\n    "{code}",' for code, description in writer["errors"]
    )
    return f"""// {WRITER_HEADER}

/// Bumped on any incompatible change of the request keys or the result layout.
pub const ABI_VERSION: u32 = {writer["abi"]};

/// Every code an error result can carry.
pub const ERROR_CODES: &[&str] = &[
{codes}
];
"""


def typescript_writer_source(writer: dict[str, Any]) -> str:
    """Render the writer's format and error-code unions."""
    formats = "\n".join(f'  "{name}",' for name, _, _ in writer["formats"])
    codes = "\n".join(
        f'  /** {description} */\n  | "{code}"'
        for code, description in writer["errors"]
    )
    return f"""// {WRITER_HEADER}

/** Every format the writer encodes, named as in the reader. */
export const writeFormats = Object.freeze([
{formats}
] as const);
/** A format the writer encodes. */
export type WriteFormat = (typeof writeFormats)[number];
/** Machine-readable cause of a `WriteError`. */
export type WriteErrorCode =
{codes};
/** ABI version of the writer library this module drives. */
export const WRITE_ABI_VERSION = {writer["abi"]};
"""


def python_writer_source(writer: dict[str, Any]) -> str:
    """Render the writer's format and error-code literals."""
    formats = "\n".join(f'    "{name}",' for name, _, _ in writer["formats"])
    codes = "\n".join(
        textwrap.indent(textwrap.fill(description, 84), "    # ") + f'\n    "{code}",'
        for code, description in writer["errors"]
    )
    return f'''"""{WRITER_HEADER}"""

from typing import Literal, TypeAlias

WriteFormat: TypeAlias = Literal[
{formats}
]
"""A format the writer encodes, named as in the reader."""
WRITE_FORMATS: tuple[WriteFormat, ...] = (
{formats}
)
"""Every `WriteFormat`."""
WriteErrorCode: TypeAlias = Literal[
{codes}
]
"""The cause of a `WriteError`."""
WRITE_ABI_VERSION = {writer["abi"]}
'''


def generated_writer_sources(writer: dict[str, Any]) -> dict[Path, str]:
    """Return every generated writer path and its contents."""
    renderers = {
        "rust": rust_writer_source,
        "rust_abi": rust_writer_abi_source,
        "typescript": typescript_writer_source,
        "python": python_writer_source,
    }
    return {path: renderers[kind](writer) for path, kind in WRITER_OUTPUTS.items()}


# The formats that no general group contains, as the guides list them.
BY_NAME = {
    "Linear": (
        "Code11",
        "Code39Extended",
        "Code32",
        "PZN",
        "MSIPlessey",
        "Pharmacode",
        "Telepen",
        "TelepenNumeric",
        "Industrial25",
        "IATA25",
        "Matrix25",
        "Datalogic25",
    ),
    "2D": ("DotCode", "HanXin", "MicroPDF417", "RMQRCode", "GS1Composite"),
    "Postal": (
        "AustraliaPost",
        "IntelligentMail",
        "JapanPost",
        "KIX",
        "KoreaPost",
        "Mailmark",
        "PLANET",
        "POSTNET",
        "RM4SCC",
    ),
}


def group_table(registry: dict[str, Any]) -> str:
    """Return the table of the groups and of the formats selected by name."""
    if sorted(sum(BY_NAME.values(), ())) != sorted(registry["optIn"]):
        msg = "BY_NAME must list every opt-in format once"
        raise ValueError(msg)
    presets = registry["presets"]

    def cell(group: str) -> str:
        members = presets[group]
        # The largest group that this one starts with.
        sizes = {
            len(names): f"`{name}` and "
            for name, names in presets.items()
            if name != group and members[: len(names)] == names
        }
        size = max(sizes, default=0)
        listed = ", ".join(f"`{name}`" for name in members[size:])
        return sizes.get(size, "") + listed

    rows = [("Selection", "Formats"), ("---", "---")]
    rows += [
        (f"`{name}`" + " (default)" * (name == "common"), cell(name))
        for name in presets
    ]
    rows.append(("`all`", "`1D` and `2D`"))
    rows += [
        (f"{kind}, by name only", ", ".join(f"`{name}`" for name in names))
        for kind, names in BY_NAME.items()
    ]
    return "\n".join(f"| {left} | {right} |" for left, right in rows)


def replaced(path: Path, marker: str, table: str) -> str:
    """Return the text of a guide with a new table between its markers."""
    begin = f"<!-- BEGIN GENERATED {marker} -->"
    end = f"<!-- END GENERATED {marker} -->"
    actual = path.read_text()
    if actual.count(begin) != 1 or actual.count(end) != 1:
        msg = f"Expected exactly one {marker} marker pair in {path.relative_to(ROOT)}"
        raise ValueError(msg)
    note = "<!-- Generated by scripts/generate_formats.py; do not edit. -->"
    before, rest = actual.split(begin)
    after = rest.split(end)[1]
    block = f"{begin}\n{note}\n<!-- prettier-ignore -->\n{table}\n\n{end}"
    return before + block + after


def generated_format_docs(registry: dict[str, Any]) -> dict[Path, str]:
    """Replace marked tables while preserving the surrounding package guides."""
    scopes = json.loads((ROOT / "config/format_scopes.json").read_text())
    names = [item[0] for item in registry["formats"]]
    if set(scopes) != set(names):
        msg = "Format scope descriptions must match config/formats.json"
        raise ValueError(msg)
    groups = registry["presets"] | {
        "all": [name for name in names if name not in registry["optIn"]]
    }
    rows = [
        ["Format identifier", *(f"`{group}`" for group in groups), "Scope"],
        ["---", *(":---:" for _ in groups), "---"],
    ]
    rows.extend(
        [f"`{name}`"]
        + ["✓" if name in members else "—" for members in groups.values()]
        + [scopes[name]]
        for name in names
    )
    widths = [max(len(row[i]) for row in rows) for i in range(len(rows[0]))]
    table = "\n".join(
        "| "
        + " | ".join(cell.ljust(width) for cell, width in zip(row, widths, strict=True))
        + " |"
        for row in rows
    )
    guides = ["README.md", "bindings/javascript/README.md", "bindings/python/README.md"]
    groups_table = group_table(registry)
    sources = {
        ROOT / name: replaced(ROOT / name, "FORMAT GROUPS", groups_table)
        for name in guides
    }
    matrix = ROOT / "docs/FORMATS.md"
    sources[matrix] = replaced(matrix, "FORMAT MATRIX", table)
    return sources


def main() -> int:
    """Write generated declarations or report drift without changing files."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    changed = False
    registry = load_registry()
    sources = generated_sources(registry, load_content_kinds())
    sources.update(generated_format_docs(registry))
    sources.update(generated_writer_sources(load_writer_registry(registry)))
    for path, expected in sources.items():
        actual = path.read_bytes().decode() if path.exists() else ""
        if actual == expected:
            continue
        changed = True
        if args.check:
            sys.stdout.writelines(
                difflib.unified_diff(
                    actual.splitlines(keepends=True),
                    expected.splitlines(keepends=True),
                    fromfile=str(path),
                    tofile=f"{path} (generated)",
                )
            )
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(expected.encode())
    return int(args.check and changed)


if __name__ == "__main__":
    raise SystemExit(main())
