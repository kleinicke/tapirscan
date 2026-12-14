"""Typed, immutable results shared by module and reusable-scanner calls."""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from math import ceil, floor
from typing import Any, Literal, NamedTuple, TypeAlias, cast

from typing_extensions import override

# Imported at runtime so typing.get_type_hints() and Pydantic can resolve fields.
from .content import Content  # noqa: TC001

# Imported at runtime so typing.get_type_hints() and Pydantic can resolve fields.
from .formats import BarcodeFormat

SCHEMA_VERSION = 2

EanAddOnPolicy: TypeAlias = Literal["ignore", "read", "require"]

ColorOrder: TypeAlias = Literal["RGB", "BGR"]

Mode: TypeAlias = Literal["low", "medium", "high", "very-high"]
Layout: TypeAlias = Literal["auto", "HW", "HWC", "CHW"]
ValueRange: TypeAlias = Literal["auto", "0_1", "0_255"]
JSONValue: TypeAlias = (
    "bool | int | float | str | list[JSONValue] | dict[str, JSONValue] | None"
)


class Point(NamedTuple):
    """A source-image coordinate in pixels."""

    x: float
    """Horizontal coordinate in pixels, counted from the left edge."""
    y: float
    """Vertical coordinate in pixels, counted from the top edge."""


class Rect(NamedTuple):
    """An integer rectangle enclosing a barcode polygon."""

    left: int
    """Left edge in pixels."""
    top: int
    """Top edge in pixels."""
    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""


@dataclass(frozen=True)
class StructuredAppend:
    """One symbol in a multipart payload; index is one-based, no auto assembly."""

    index: int
    """Position of this symbol in the sequence, counted from one."""
    count: int
    """Number of symbols in the sequence."""
    id: str | None = None
    """Identifier of the sequence, or None if not supplied."""
    parity: int | None = None
    """Parity of the sequence, or None if not supplied."""


@dataclass(frozen=True)
class Composite:
    """The parts of a GS1 Composite read.

    `text` starts with the linear symbol's element string, `linear_length`
    characters long; the 2D component's element string follows.
    """

    linear_format: BarcodeFormat
    """Format of the linear symbol."""
    linear_length: int
    """Characters of `Barcode.text` that belong to the linear symbol."""


@dataclass(frozen=True)
class Barcode:
    """An immutable decoded barcode value and its source geometry."""

    text: str
    """Decoded text."""
    polygon: tuple[Point, ...]
    """Four `Point` corners in source-image coordinates."""
    format: BarcodeFormat
    """Format identifier of the symbol."""
    support: int = 0
    """Reader-specific ranking evidence used by `ScanResult.best`; not a probability."""
    gs1: bool | None = None
    """GS1 indicator, or None if the reader does not supply it."""
    reader_initialization: bool | None = None
    """Reader-initialization flag of Data Matrix, PDF417, Aztec, MaxiCode and
    Code 128; None for other formats."""
    structured_append: StructuredAppend | None = None
    """Position in a multipart payload, or None."""
    ean_add_on: str | None = None
    """EAN/UPC supplement; set when `ean_add_on_policy` is `"read"` or `"require"`."""
    payload_bytes: bytes | None = None
    """Decoded payload bytes before character-set interpretation, or None if
    not available."""
    content: Content | None = None
    """Structured content of `text`, parsed while scanning; None for plain text."""
    codabar_start_stop: str | None = None
    """Codabar start and stop characters (A to D) in reading order, such as "AB";
    `text` omits them. None for other formats."""
    composite: Composite | None = None
    """The linear part of a GS1 Composite read; None for other reads."""

    def as_dict(self) -> dict[str, JSONValue]:
        """Return JSON-compatible public fields, with payload bytes as integers.

        `content` is `{"kind": ..., "fields": [{"name": ..., "value": ...}]}`,
        or None for plain text.
        """
        content = self.content
        return {
            "text": self.text,
            "format": str(self.format),
            "polygon": [[p.x, p.y] for p in self.polygon],
            "rect": dict(self.rect._asdict()),
            "support": self.support,
            "gs1": self.gs1,
            "reader_initialization": self.reader_initialization,
            "structured_append": (
                {
                    "index": self.structured_append.index,
                    "count": self.structured_append.count,
                    "id": self.structured_append.id,
                    "parity": self.structured_append.parity,
                }
                if self.structured_append
                else None
            ),
            "ean_add_on": self.ean_add_on,
            "codabar_start_stop": self.codabar_start_stop,
            "composite": (
                {
                    "linear_format": str(self.composite.linear_format),
                    "linear_length": self.composite.linear_length,
                }
                if self.composite
                else None
            ),
            "payload_bytes": list(self.payload_bytes)
            if self.payload_bytes is not None
            else None,
            "content": (
                {
                    "kind": content.kind,
                    "fields": [
                        {"name": f.name, "value": f.value} for f in content.fields
                    ],
                }
                if content
                else None
            ),
        }

    @property
    def rect(self) -> Rect:
        """Return the enclosing integer rectangle."""
        left = floor(min(p.x for p in self.polygon))
        top = floor(min(p.y for p in self.polygon))
        return Rect(
            left,
            top,
            ceil(max(p.x for p in self.polygon)) - left,
            ceil(max(p.y for p in self.polygon)) - top,
        )


@dataclass(frozen=True)
class Proposal:
    """A localized region and its heuristic localization score."""

    polygon: tuple[Point, ...]
    score: float


@dataclass(frozen=True)
class SearchWindow:
    """An attempted search area, which need not contain a barcode."""

    polygon: tuple[Point, ...]
    candidate_index: int
    kind: str


@dataclass(frozen=True)
class Candidate:
    """Decode outcomes and status for one attempted region."""

    candidate_index: int
    polygon: tuple[Point, ...]
    detections: tuple[Barcode, ...]
    unfinished: bool
    error: bool
    error_detail: str | None
    elapsed_ms: float


@dataclass(frozen=True)
class UndecodedRegion:
    """Source geometry with no accepted decode; format is a reader hint."""

    polygon: tuple[Point, ...]
    """Region corners in source-image coordinates."""
    format: str
    """Reader format hint; `"Unknown"` when unavailable."""


@dataclass(frozen=True)
class Regions:
    """Requested localization proposals and attempted-region evidence."""

    proposals: tuple[Proposal, ...] | None
    """Localization proposals; None when the reader does not expose them."""
    search_windows: tuple[SearchWindow, ...] | None
    """Attempted search areas; None when the reader does not expose them."""
    candidates: tuple[Candidate, ...]
    omitted: int | None
    """Number of omitted proposals; None when the reader does not count them."""
    work_limited: bool
    undecoded: tuple[UndecodedRegion, ...] = ()


class ImageSize(NamedTuple):
    """Dimensions of the supplied scan image, in pixels."""

    width: int
    """Image width in pixels."""
    height: int
    """Image height in pixels."""


@dataclass(frozen=True)
class BarcodeEvidence:
    """Diagnostic evidence for one decoded barcode, in result order."""

    support: int
    axis: int
    candidate_indices: tuple[int, ...]


@dataclass(frozen=True)
class Diagnostics:
    """Explicitly requested search evidence and native diagnostic JSON."""

    regions: Regions | None
    """Localization and attempted-region evidence, or None when the report has none."""
    barcodes: tuple[BarcodeEvidence, ...]
    """Evidence for each decoded barcode, in result order."""
    _json: bytes = field(repr=False, compare=False)

    def to_raw_dict(self) -> dict[str, JSONValue]:
        """Return an independent copy of the native diagnostic payload."""
        return cast("dict[str, JSONValue]", json.loads(self._json))


@dataclass(frozen=True)
class ScanResult:
    """Decoded values and their locations; no diagnostic collection."""

    barcodes: tuple[Barcode, ...]
    """Decoded barcodes."""

    @property
    def best(self) -> Barcode | None:
        """Highest-support read, first on ties, or None; support is not confidence."""
        winner: Barcode | None = None
        for barcode in self.barcodes:
            if winner is None or barcode.support > winner.support:
                winner = barcode
        return winner

    @property
    def values(self) -> list[str]:
        """Return an independent list of decoded strings."""
        return [barcode.text for barcode in self.barcodes]

    def as_dict(self) -> dict[str, JSONValue]:
        """Return an independent JSON-compatible result."""
        selected = self.best
        return {
            "barcodes": [barcode.as_dict() for barcode in self.barcodes],
            "values": list(self.values),
            "best": selected.as_dict() if selected is not None else None,
        }


@dataclass(frozen=True)
class InspectionResult(ScanResult):
    """Inspection report with decoded barcodes and optional engine evidence."""

    mode: Mode
    """Effort mode used."""
    elapsed_ms: float
    """Native scan time in milliseconds, excluding image conversion."""
    undecoded: tuple[UndecodedRegion, ...]
    """Localized regions without an accepted decode."""
    image: ImageSize
    """Dimensions of the supplied pixels."""
    diagnostics: Diagnostics
    """Engine evidence; its fields may change between releases."""

    @override
    def as_dict(self) -> dict[str, JSONValue]:
        """Return independent JSON-compatible public results, excluding diagnostics.

        Use diagnostics.to_raw_dict() separately when engine evidence is needed.
        """
        return {
            "barcodes": [barcode.as_dict() for barcode in self.barcodes],
            "values": list(self.values),
            "best": self.best.as_dict() if self.best is not None else None,
            "image": dict(self.image._asdict()),
            "mode": self.mode,
            "elapsed_ms": self.elapsed_ms,
            "undecoded": [
                {"format": r.format, "polygon": [[p.x, p.y] for p in r.polygon]}
                for r in self.undecoded
            ],
        }


def _polygon(points: list[list[float]]) -> tuple[Point, ...]:
    return tuple(Point(x, y) for x, y in points)


def _barcode(value: dict[str, Any]) -> Barcode:
    append = value.get("structuredAppend")
    composite = value.get("composite")
    return Barcode(
        value["text"],
        _polygon(value["polygon"]),
        BarcodeFormat(value.get("format", "EAN13")),
        value.get("support", 0),
        value.get("gs1"),
        value.get("readerInitialization"),
        StructuredAppend(**append) if append is not None else None,
        value.get("eanAddOn"),
        bytes(value["bytes"]) if "bytes" in value else None,
        codabar_start_stop=value.get("codabarStartStop"),
        composite=Composite(
            BarcodeFormat(composite["linearFormat"]), composite["linearLength"]
        )
        if composite is not None
        else None,
    )


def _diagnostics(raw: bytes, undecoded: tuple[UndecodedRegion, ...]) -> Diagnostics:
    """Build diagnostic evidence from the engine report.

    Public result fields come from typed native accessors; this report only feeds
    `diagnostics`, whose fields may change between releases.
    """
    value: dict[str, Any] = json.loads(raw)
    if value["schemaVersion"] != SCHEMA_VERSION:
        msg = "Unsupported native diagnostic schema"
        raise RuntimeError(msg)
    frame = value["scan"]
    regions = None
    if "localization" in value or "regions" in frame:
        loc = value.get(
            "localization", {"proposals": [], "omitted": 0, "workLimited": False}
        )
        regions = Regions(
            tuple(
                Proposal(_polygon(p["polygon"]), p["score"]) for p in loc["proposals"]
            )
            if "localization" in value
            else None,
            tuple(
                SearchWindow(_polygon(w["polygon"]), w["candidateIndex"], w["kind"])
                for w in value.get("searchWindows", [])
            )
            if "searchWindows" in value
            else None,
            tuple(
                Candidate(
                    c["candidate_index"],
                    _polygon(c["coverage"]),
                    tuple(_barcode(d) for d in c["detections"]),
                    c["unfinished"],
                    c["error"],
                    c["error_detail"],
                    c["ms"],
                )
                for c in frame.get("candidates", [])
            ),
            loc["omitted"],
            loc["workLimited"],
            undecoded,
        )
    return Diagnostics(
        regions,
        tuple(
            BarcodeEvidence(
                b["support"],
                b.get("axis", 0),
                tuple(b.get("candidate_indices", ())),
            )
            for b in frame["barcodes"]
        ),
        raw,
    )
