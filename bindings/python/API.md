# Python API reference

Every public name of the `tapirscan` package, generated from its docstrings
and type annotations by `scripts/python_api_reference.py`. The
[Python guide](README.md) explains how to use them.

## tapirscan

Scanning, results and formats.

**Functions:** `inspect`, `parse_content`, `scan`, `scan_many`

**Classes:** `Barcode`, `BarcodeFormat`, `Composite`, `Content`, `ContentField`, `Diagnostics`, `ImageSize`, `InspectionResult`, `PixelImage`, `Point`, `Rect`, `ScanEntry`, `Scanner`, `ScanResult`, `ScanSession`, `StructuredAppend`, `UndecodedRegion`

**Exceptions:** `ScannerError`

**Types and constants:** `ColorOrder`, `common_formats`, `common_linear_formats`, `ContentKind`, `EanAddOnPolicy`, `Format`, `FormatSelection`, `gs1_formats`, `ImageInput`, `Layout`, `linear_formats`, `matrix_formats`, `Mode`, `retail_formats`, `ValueRange`

### tapirscan.inspect

```python
def inspect(
    image: ImageInput,
    *,
    mode: Mode = 'medium',
    ean_add_on_policy: EanAddOnPolicy = 'ignore',
    parallel: bool | None = None,
    library_dir: str | os.PathLike[str] | None = None,
    formats: FormatSelection | None = None,
    stop_after_first: bool = False,
    layout: Layout = 'auto',
    value_range: ValueRange = 'auto',
    color_order: ColorOrder = 'RGB',
) -> InspectionResult
```

Inspect one image, including timing and engine diagnostics.

### tapirscan.parse_content

```python
def parse_content(
    source: str | Barcode,
    *,
    gs1: bool | None = None,
    library_dir: str | os.PathLike[str] | None = None,
) -> Content | None
```

Recognize the structure of decoded text, or of a barcode.

`gs1=True` parses the text as a GS1 element string with GS (0x1D)
separators; for a barcode it defaults to the barcode's GS1 flag. A
barcode's format settles text that is ambiguous alone, such as an ITF-14
GTIN or a Deutsche Post Leitcode. Returns None for text without
recognized structure.

### tapirscan.scan

```python
def scan(
    image: ImageInput,
    *,
    mode: Mode = 'medium',
    ean_add_on_policy: EanAddOnPolicy = 'ignore',
    parallel: bool | None = None,
    library_dir: str | os.PathLike[str] | None = None,
    formats: FormatSelection | None = None,
    stop_after_first: bool = False,
    layout: Layout = 'auto',
    value_range: ValueRange = 'auto',
    color_order: ColorOrder = 'RGB',
) -> ScanResult
```

Scan one image; create a Scanner to reuse its mode and supplement policy.

### tapirscan.scan_many

```python
def scan_many(
    images: Iterable[ImageInput],
    *,
    mode: Mode = 'medium',
    ean_add_on_policy: EanAddOnPolicy = 'ignore',
    parallel: bool = False,
    library_dir: str | os.PathLike[str] | None = None,
    formats: FormatSelection | None = None,
    stop_after_first: bool = False,
    layout: Layout = 'auto',
    value_range: ValueRange = 'auto',
    color_order: ColorOrder = 'RGB',
    workers: int | None = None,
) -> list[ScanResult]
```

Scan several images on worker threads; results keep the input order.

Each worker thread uses its own Scanner, and scanning releases the GIL, so
throughput scales with CPU cores. Because the workers already keep every core
busy, each scanner runs its formats on one thread unless `parallel` is true.
`workers` defaults to the CPUs this process
may use. Images are consumed lazily, at most two per worker ahead of the
scans, so a yielded array must not be modified until `scan_many` returns;
yield a new array per image. Once a scan has failed, no further images are
consumed; images taken while the failing scan ran are still scanned, and the
earliest failure in input order is raised once the started scans finish.

### tapirscan.Barcode

```python
class Barcode
```

An immutable decoded barcode value and its source geometry.

Fields:

- `text: str`: Decoded text.
- `polygon: tuple[Point, ...]`: Four `Point` corners in source-image coordinates.
- `format: BarcodeFormat`: Format identifier of the symbol.
- `support: int = 0`: Reader-specific ranking evidence used by `ScanResult.best`; not a probability.
- `gs1: bool | None = None`: GS1 indicator, or None if the reader does not supply it.
- `reader_initialization: bool | None = None`: Reader-initialization flag of Data Matrix, PDF417, Aztec, MaxiCode and
  Code 128; None for other formats.
- `structured_append: StructuredAppend | None = None`: Position in a multipart payload, or None.
- `ean_add_on: str | None = None`: EAN/UPC supplement; set when `ean_add_on_policy` is `"read"` or `"require"`.
- `payload_bytes: bytes | None = None`: Decoded payload bytes before character-set interpretation, or None if
  not available.
- `content: Content | None = None`: Structured content of `text`, parsed while scanning; None for plain text.
- `codabar_start_stop: str | None = None`: Codabar start and stop characters (A to D) in reading order, such as "AB";
  `text` omits them. None for other formats.
- `composite: Composite | None = None`: The linear part of a GS1 Composite read; None for other reads.
- `symbology_identifier: str | None = None`: ISO/IEC 15424 identifier ("AIM identifier") such as "]C1", which tells a
  receiver of `text` its symbology and whether it is GS1 data; None for formats
  without a code of their own. `text` does not contain it.
- `rect: Rect` (read-only property): Return the enclosing integer rectangle.

#### Barcode.as_dict

```python
def as_dict() -> dict[str, JSONValue]
```

Return JSON-compatible public fields, with payload bytes as integers.

`content` is `{"kind": ..., "fields": [{"name": ..., "value": ...}]}`,
or None for plain text.

### tapirscan.BarcodeFormat

```python
class BarcodeFormat(str, Enum)
```

The format names as an enum, each member equal to its name.

Members:

- `EAN13 = 'EAN13'`
- `UPCA = 'UPCA'`
- `EAN8 = 'EAN8'`
- `UPCE = 'UPCE'`
- `CODE128 = 'Code128'`
- `CODE39 = 'Code39'`
- `ITF = 'ITF'`
- `CODABAR = 'Codabar'`
- `CODE93 = 'Code93'`
- `QR_CODE = 'QRCode'`
- `DATA_MATRIX = 'DataMatrix'`
- `PDF417 = 'PDF417'`
- `AZTEC = 'Aztec'`
- `DATA_BAR = 'DataBar'`
- `DATA_BAR_EXPANDED = 'DataBarExpanded'`
- `MAXI_CODE = 'MaxiCode'`
- `CODE32 = 'Code32'`
- `PZN = 'PZN'`
- `MSI_PLESSEY = 'MSIPlessey'`
- `INDUSTRIAL25 = 'Industrial25'`
- `PHARMACODE = 'Pharmacode'`
- `DATA_BAR_LIMITED = 'DataBarLimited'`
- `MICRO_QR_CODE = 'MicroQRCode'`
- `CODE39EXTENDED = 'Code39Extended'`
- `IATA25 = 'IATA25'`
- `MATRIX25 = 'Matrix25'`
- `TELEPEN = 'Telepen'`
- `TELEPEN_NUMERIC = 'TelepenNumeric'`
- `MICRO_PDF417 = 'MicroPDF417'`
- `RMQR_CODE = 'RMQRCode'`
- `RM4SCC = 'RM4SCC'`
- `KIX = 'KIX'`
- `AUSTRALIA_POST = 'AustraliaPost'`
- `JAPAN_POST = 'JapanPost'`
- `INTELLIGENT_MAIL = 'IntelligentMail'`
- `HAN_XIN = 'HanXin'`
- `DOT_CODE = 'DotCode'`
- `MAILMARK = 'Mailmark'`
- `CODE11 = 'Code11'`
- `KOREA_POST = 'KoreaPost'`
- `POSTNET = 'POSTNET'`
- `PLANET = 'PLANET'`
- `GS1_COMPOSITE = 'GS1Composite'`
- `DATALOGIC25 = 'Datalogic25'`

### tapirscan.Composite

```python
class Composite
```

The parts of a GS1 Composite read.

`text` starts with the linear symbol's element string, `linear_length`
characters long; the 2D component's element string follows.

Fields:

- `linear_format: BarcodeFormat`: Format of the linear symbol.
- `linear_length: int`: Characters of `Barcode.text` that belong to the linear symbol.

### tapirscan.Content

```python
class Content
```

Structured content of decoded text, with fields in payload order.

Fields:

- `kind: ContentKind`: Kind of structured content, such as `"GS1"`.
- `fields: tuple[ContentField, ...]`: Fields in payload order.

#### Content.get

```python
def get(name: str) -> str | None
```

Return the first value of a field, or None.

#### Content.get_all

```python
def get_all(name: str) -> list[str]
```

Return every value of a field in payload order.

### tapirscan.ContentField

```python
class ContentField(NamedTuple)
```

One named value; names repeat where the payload repeats them.

Fields:

- `name: str`: Field name; names repeat where the payload repeats them.
- `value: str`: Field value.

### tapirscan.Diagnostics

```python
class Diagnostics
```

Explicitly requested search evidence and native diagnostic JSON.

Fields:

- `regions: Regions | None`: Localization and attempted-region evidence, or None when the report has none.
- `barcodes: tuple[BarcodeEvidence, ...]`: Evidence for each decoded barcode, in result order.

#### Diagnostics.to_raw_dict

```python
def to_raw_dict() -> dict[str, JSONValue]
```

Return an independent copy of the native diagnostic payload.

### tapirscan.ImageSize

```python
class ImageSize(NamedTuple)
```

Dimensions of the supplied scan image, in pixels.

Fields:

- `width: int`: Image width in pixels.
- `height: int`: Image height in pixels.

### tapirscan.InspectionResult

```python
class InspectionResult(ScanResult)
```

Inspection report with decoded barcodes and optional engine evidence.

Fields:

- `mode: Mode`: Effort mode used.
- `elapsed_ms: float`: Native scan time in milliseconds, excluding image conversion.
- `undecoded: tuple[UndecodedRegion, ...]`: Localized regions without an accepted decode.
- `image: ImageSize`: Dimensions of the supplied pixels.
- `diagnostics: Diagnostics`: Engine evidence; its fields may change between releases.

#### InspectionResult.as_dict

```python
def as_dict() -> dict[str, JSONValue]
```

Return independent JSON-compatible public results, excluding diagnostics.

Use diagnostics.to_raw_dict() separately when engine evidence is needed.

### tapirscan.PixelImage

```python
class PixelImage
```

Decoded byte pixels. Dimensions and storage options are keyword-only.

channels is 1 (gray), 3 (RGB) or 4 (RGBA). Alpha is ignored.
stride defaults to width * channels; larger values allow row padding.
The caller owns data; scanning snapshots its addressed bytes.

Fields:

- `data: RawPixels`: Decoded pixel bytes, not an encoded JPEG or PNG file.
- `width: int = field(kw_only=True)`: Width in pixels, at least 3.
- `height: int = field(kw_only=True)`: Height in pixels, at least 3.
- `channels: int = field(default=1, kw_only=True)`: 1 (gray), 3 (RGB) or 4 (RGBA); alpha is ignored.
- `stride: int | None = field(default=None, kw_only=True)`: Bytes between row starts; None means `width * channels`.

### tapirscan.Point

```python
class Point(NamedTuple)
```

A source-image coordinate in pixels.

Fields:

- `x: float`: Horizontal coordinate in pixels, counted from the left edge.
- `y: float`: Vertical coordinate in pixels, counted from the top edge.

### tapirscan.Rect

```python
class Rect(NamedTuple)
```

An integer rectangle enclosing a barcode polygon.

Fields:

- `left: int`: Left edge in pixels.
- `top: int`: Top edge in pixels.
- `width: int`: Width in pixels.
- `height: int`: Height in pixels.

### tapirscan.ScanEntry

```python
class ScanEntry
```

Accepted units of a format/text pair, not a physical-object count.

Fields:

- `format: BarcodeFormat`: Format of the accepted barcode.
- `text: str`: Decoded text of the accepted barcode.
- `quantity: int`: Number of accepted units.

### tapirscan.Scanner

```python
class Scanner(
    mode: Mode = 'medium',
    *,
    formats: FormatSelection | None = None,
    ean_add_on_policy: EanAddOnPolicy = 'ignore',
    parallel: bool | None = None,
    library_dir: str | os.PathLike[str] | None = None,
) -> None
```

A reusable scanner. Use a context manager or call close().

library_dir may also be supplied through TAPIRSCAN_LIBRARY_DIR; otherwise the
bundled library is used.
Installed packages never search the cwd.
Results are immutable typed objects and remain valid after close/next scan.

Fields:

- `mode: Mode` (read-only property): The compiled effort mode selected at creation.
- `ean_add_on_policy: EanAddOnPolicy` (read-only property): The EAN/UPC supplement policy selected at creation.
- `parallel: bool | None` (read-only property): Requested threading; None follows the process default.
- `formats: tuple[Format, ...]` (read-only property): Default formats; individual scans may override this selection.

#### Scanner.scan

```python
def scan(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    stop_after_first: bool = False,
    layout: Layout = 'auto',
    value_range: ValueRange = 'auto',
    color_order: ColorOrder = 'RGB',
) -> ScanResult
```

Return decoded barcodes with source-image positions.

#### Scanner.inspect

```python
def inspect(
    image: ImageInput,
    *,
    formats: FormatSelection | None = None,
    stop_after_first: bool = False,
    layout: Layout = 'auto',
    value_range: ValueRange = 'auto',
    color_order: ColorOrder = 'RGB',
) -> InspectionResult
```

Inspect barcodes, unread regions, timing and engine diagnostics.

#### Scanner.close

```python
def close() -> None
```

Release the native scanner handle; repeated calls are safe.

### tapirscan.ScanResult

```python
class ScanResult
```

Decoded values and their locations; no diagnostic collection.

Fields:

- `barcodes: tuple[Barcode, ...]`: Decoded barcodes.
- `best: Barcode | None` (read-only property): Highest-support read, first on ties, or None; support is not confidence.
- `values: list[str]` (read-only property): Return an independent list of decoded strings.

#### ScanResult.as_dict

```python
def as_dict() -> dict[str, JSONValue]
```

Return an independent JSON-compatible result.

### tapirscan.ScanSession

```python
class ScanSession(*, mode: Literal['single', 'list'] = 'single') -> None
```

Preview single/list workflow. Confine each session to one thread.

Repeated identities are ignored until reset unless repeat=True is explicit.
The caller owns camera control and persistence. Finished sessions are locked.

Fields:

- `mode: Literal['single', 'list']` (read-only property): Workflow selected at construction.
- `entries: tuple[ScanEntry, ...]` (read-only property): Immutable snapshot in first-acceptance order, independent of later edits.
- `finished: bool` (read-only property): True after finish(), or the first acceptance in single mode.
- `can_undo: bool` (read-only property): Whether the latest accepted unit can be undone.

#### ScanSession.accept

```python
def accept(barcode: Barcode, /, *, repeat: bool = False) -> bool
def accept(
    barcode_format: Format | BarcodeFormat,
    text: str,
    /,
    *,
    repeat: bool = False,
) -> bool
```

Accept one unit of a scan result, or of a format and text.

repeat=True must represent an intentional user action. False means a
duplicate or finished session. Empty decoded text is preserved.

#### ScanSession.undo

```python
def undo() -> bool
```

Reverse the last accepted unit; false when empty or finished.

#### ScanSession.finish

```python
def finish() -> tuple[ScanEntry, ...]
```

Lock acceptance and return a snapshot. Does not stop a camera.

#### ScanSession.reset

```python
def reset() -> None
```

Begin an empty session in the same mode; old snapshots stay unchanged.

### tapirscan.StructuredAppend

```python
class StructuredAppend
```

One symbol in a multipart payload; index is one-based, no auto assembly.

Fields:

- `index: int`: Position of this symbol in the sequence, counted from one.
- `count: int`: Number of symbols in the sequence.
- `id: str | None = None`: Identifier of the sequence, or None if not supplied.
- `parity: int | None = None`: Parity of the sequence, or None if not supplied.

### tapirscan.UndecodedRegion

```python
class UndecodedRegion
```

Source geometry with no accepted decode; format is a reader hint.

Fields:

- `polygon: tuple[Point, ...]`: Region corners in source-image coordinates.
- `format: str`: Reader format hint; `"Unknown"` when unavailable.

### tapirscan.ScannerError

```python
class ScannerError(status: int, message: str) -> None
```

A native scanner failure; `code` matches the JavaScript error codes.

Fields:

- `status`: Native status code.
- `code`: Error code shared with JavaScript: `"invalid_input"`, `"disposed"` or
  `"engine"`.

### tapirscan.ColorOrder

```python
ColorOrder: TypeAlias = Literal['RGB', 'BGR']
```

### tapirscan.common_formats

```python
common_formats: tuple[Format, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF', 'QRCode', 'DataMatrix')
```

### tapirscan.common_linear_formats

```python
common_linear_formats: tuple[Format, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF')
```

### tapirscan.ContentKind

```python
ContentKind: TypeAlias = Literal['GS1', 'URL', 'Email', 'Phone', 'SMS', 'Geo', 'WiFi', 'Contact', 'Calendar', 'SwissQRBill', 'EPCPayment', 'HIBC', 'VIN', 'AAMVA', 'ISBN', 'Leitcode', 'Identcode', 'UPUS10', 'DPD', 'UPNQR', 'Mailmark2D']
```

### tapirscan.EanAddOnPolicy

```python
EanAddOnPolicy: TypeAlias = Literal['ignore', 'read', 'require']
```

### tapirscan.Format

```python
Format: TypeAlias = Literal['EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF', 'Codabar', 'Code93', 'QRCode', 'DataMatrix', 'PDF417', 'Aztec', 'DataBar', 'DataBarExpanded', 'MaxiCode', 'Code32', 'PZN', 'MSIPlessey', 'Industrial25', 'Pharmacode', 'DataBarLimited', 'MicroQRCode', 'Code39Extended', 'IATA25', 'Matrix25', 'Telepen', 'TelepenNumeric', 'MicroPDF417', 'RMQRCode', 'RM4SCC', 'KIX', 'AustraliaPost', 'JapanPost', 'IntelligentMail', 'HanXin', 'DotCode', 'Mailmark', 'Code11', 'KoreaPost', 'POSTNET', 'PLANET', 'GS1Composite', 'Datalogic25']
```

### tapirscan.FormatSelection

```python
FormatSelection: TypeAlias = Format | BarcodeFormat | Sequence[Format | BarcodeFormat] | Literal['retail', 'common1D', 'common', '1D', '2D', 'gs1', 'all']
```

### tapirscan.gs1_formats

```python
gs1_formats: tuple[Format, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE', 'ITF', 'Code128', 'DataBar', 'DataBarExpanded', 'DataBarLimited', 'GS1Composite', 'DataMatrix', 'QRCode')
```

### tapirscan.ImageInput

```python
ImageInput: TypeAlias = 'PixelImage | np.ndarray[Any, Any] | Image | Tensor'
```

### tapirscan.Layout

```python
Layout: TypeAlias = Literal['auto', 'HW', 'HWC', 'CHW']
```

### tapirscan.linear_formats

```python
linear_formats: tuple[Format, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF', 'Codabar', 'Code93', 'DataBar', 'DataBarExpanded', 'DataBarLimited')
```

### tapirscan.matrix_formats

```python
matrix_formats: tuple[Format, ...] = ('QRCode', 'DataMatrix', 'PDF417', 'Aztec', 'MaxiCode', 'MicroQRCode')
```

### tapirscan.Mode

```python
Mode: TypeAlias = Literal['low', 'medium', 'high', 'very-high']
```

### tapirscan.retail_formats

```python
retail_formats: tuple[Format, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE')
```

### tapirscan.ValueRange

```python
ValueRange: TypeAlias = Literal['auto', '0_1', '0_255']
```

## tapirscan.write

Barcode generation, verification and test scenes.

**Functions:** `encode`, `image`, `library_path`, `random_scene`, `scene`, `svg`, `verify`

**Classes:** `Bottle`, `ClutterBackground`, `Code`, `CodeTruth`, `EncodedSymbol`, `Glare`, `ImageBackground`, `Logo`, `Occluder`, `RandomCode`, `RandomScene`, `RandomSpecular`, `RenderOptions`, `Scene`, `SceneEffects`, `SolidBackground`, `Specular`, `SymbolOptions`, `TextureBackground`, `TransparentBackground`, `VerifyContrast`, `VerifyFailure`, `VerifyOptions`, `VerifyResult`, `WrittenImage`

**Exceptions:** `WriteError`

**Types and constants:** `DamageKind`, `Draw`, `EyeShape`, `GradientBackground`, `ModuleShape`, `OccluderKind`, `SceneBackground`, `Variant`, `WRITE_FORMATS`, `WriteErrorCode`, `WriteFormat`

### tapirscan.write.encode

```python
def encode(
    format: WriteFormat | BarcodeFormat,
    data: Payload,
    **options: Unpack[SymbolOptions] = {},
) -> EncodedSymbol
```

Encode `data` (text as UTF-8, or bytes) into a module grid.

### tapirscan.write.image

```python
def image(
    format: WriteFormat | BarcodeFormat,
    data: Payload,
    *,
    channels: Literal[1, 4] = 1,
    **options: Unpack[RenderOptions] = {},
) -> WrittenImage
```

Encode and draw at `module_size` pixels per module (fractional is fine).

### tapirscan.write.library_path

```python
def library_path(library_dir: str | os.PathLike[str] | None = None) -> Path
```

Locate the writer in `library_dir`, `TAPIRSCAN_LIBRARY_DIR` or the wheel.

### tapirscan.write.random_scene

```python
def random_scene(
    width: int,
    height: int,
    codes: Sequence[RandomCode | Code],
    *,
    seed: int | str = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: Mapping[str, Draw | Glare] | None = None,
    random: float = 0.5,
    random_effects: float | None = None,
    decoys: int = 0,
) -> RandomScene
```

Draw the open options of a scene from `seed` and return it exactly.

The same seed, spec and writer library give the same `RandomScene` (and
image) on every binding. A code without `at` is placed where it fits and
overlaps no other code. `random` (0-1, default 0.5) is the strength of the
codes' `"auto"` draws (0 draws nothing), `random_effects` that of the
whole-image effects (default `random`); an effect you give, as a number
or a `(lo, hi)` range, wins. A bare bottle color gets random proportions.
Render the result with `RandomScene.render`.

### tapirscan.write.scene

```python
def scene(
    width: int,
    height: int,
    codes: Sequence[Code],
    *,
    seed: int | str = 0,
    channels: Literal[1, 4] = 1,
    background: SceneBackground | None = None,
    effects: SceneEffects | None = None,
    decoys: int = 0,
) -> Scene
```

Draw codes exactly as given onto a canvas; nothing is drawn at random.

The same arguments give the same image with the same writer library
(`seed` only drives textures: noise, grain, warp waves, creases).
Every code needs `at`. `random_scene` draws the open options from a
seed and returns such an exact scene.

`channels` is 1 (gray, default) or 4 (RGBA; a transparent background or a
color with alpha below 255 needs it). `background` is
`{"type": "solid", "color": "RRGGBB"}` (`RRGGBBAA` also works),
`{"type": "gradient", "from": ..., "to": ...}`,
`{"type": "texture", "color": ..., "amount": 0.3}`, `{"type": "clutter"}`,
`{"type": "transparent"}` (an RGBA image with a real alpha channel)
or `{"type": "image", "image": photo}` to draw on a photo (see
`ImageBackground`); pass the photo's size to keep it unscaled. `effects`
are the whole-image effects. `decoys` (0-255) adds up to that many
barcode-like patches that are not codes, away from the codes: only as many
as find room, listed in `Scene.decoys`.

### tapirscan.write.svg

```python
def svg(
    format: WriteFormat | BarcodeFormat,
    data: Payload,
    **options: Unpack[RenderOptions] = {},
) -> str
```

Encode to an SVG document; `module_size` is a module's size in user units.

### tapirscan.write.verify

```python
def verify(
    format: WriteFormat | BarcodeFormat,
    data: Payload,
    *,
    scanner_mode: Literal['low', 'medium', 'high', 'very-high'] = 'medium',
    **options: Unpack[VerifyOptions] = {},
) -> VerifyResult
```

Self-check: draw the code small, tilted and softened, and read it back.

Renders at module sizes 2.5, 3 and 4 px, upright and rotated 15 degrees,
each with and without a mild 3x3 box blur (12 tries), and decodes each with
the Tapirscan scanner restricted to `format`. The scanner is loaded here,
never when this module is imported. This is a check of the artwork, not a
replacement for testing the printed or displayed code on the phones and
scanners it is meant for.

Raises `WriteError` for options the writer rejects, as `image` does (a styled
code with too little contrast never gets drawn).

### tapirscan.write.Bottle

```python
class Bottle(TypedDict)
```

An opaque bottle around a curved label; only `color` is required.

Fields:

- `color: str`: Opaque body color `RRGGBB`.
- `cap: NotRequired[str]`: Cap color (default `ebebe6`).
- `top: NotRequired[float]`: 0-3: body above the label's top edge, in label heights (default 0.4).
- `bottom: NotRequired[float]`: 0-5: body below the label's bottom edge, in label heights (default 1.05).
- `shoulder: NotRequired[float]`: 0.05-3: length of the shoulder to the neck (default 0.7).
- `neck: NotRequired[float]`: 0.1-0.95: neck radius as a share of the body's (default 0.375).
- `neck_length: NotRequired[float]`: 0-3: length of the neck (default 0.6).
- `cap_length: NotRequired[float]`: 0.05-2: length of the cap (default 0.35).

### tapirscan.write.ClutterBackground

```python
class ClutterBackground(TypedDict)
```

Random shapes and lines over a texture.

Fields:

- `type: Literal['clutter']`: Discriminator; always "clutter".

### tapirscan.write.Code

```python
class Code
```

One code placed exactly in a scene; unset distortions stay off.

Nothing is drawn at random: `scene` renders what is given. Ranges are
inclusive; `scene` raises `WriteError` for values outside them. For codes
whose open options are drawn from a seed, see `RandomCode` and `random_scene`.

Fields:

- `format: WriteFormat | BarcodeFormat`: Format to write.
- `data: Payload`: Text (encoded as UTF-8) or bytes to encode.
- `at: tuple[float, float] | None = None`: Centre of the label in pixels; `scene` needs it, `random_scene` places a
  code without.
- `seed: int | str | None = None`: Seed of this code's texture realisations (noise, grain, warp waves,
  creases, damage marks, occluder shapes), up to 2**64 - 1 (an int or decimal
  digits). Unset: the scene seed mixed with a key of the code's format and
  text (identical codes are numbered), so adding or reordering codes never
  changes the others.
- `module_size: float | None = None`: Smallest module size in pixels after distortion, above 0 to 1000 (default 3).
- `rotate: float | None = None`: Clockwise rotation in degrees.
- `tilt: tuple[float, float] | None = None`: Perspective yaw and pitch in degrees, each -85 to 85.
- `distance: float | None = None`: Camera distance in label diagonals, 0.5-100 (default 2.5); less is stronger.
- `curve: float | None = None`: 0-80: wrap around a bottle, in degrees the label's half width covers.
- `warp: float | None = None`: 0-10: smooth paper warp amplitude in modules.
- `crumple: float | None = None`: 0-5: crumpled paper, height scale of sharp folds in modules (typically 0.5-3).
- `mirror: bool = False`: Draw the code mirrored.
- `invert: bool = False`: Draw the code light on dark.
- `foreground: str | None = None`: Ink color, `RRGGBB` or `RRGGBBAA` (alpha makes the ink translucent).
- `background: str | None = None`: Label color (`RRGGBB` or `RRGGBBAA`), or `"transparent"` for bare ink.
- `contrast: float | None = None`: 0-1: contrast between ink and label (default 1, the colors as given).
- `print_growth: float | None = None`: -1 to 1: print gain (positive) or loss in modules.
- `quiet_zone: QuietZone | None = None`: Quiet zone in modules, one whole number or `(left, right, top, bottom)`.
- `bar_height: int | None = None`: Bar height in modules for linear codes, 1-65535.
- `human_readable: bool = False`: Print the human-readable text; distortions apply to it too.
- `guard_bars: bool | None = None`: Longer guard bars on EAN and UPC codes; unset means on.
- `asterisks: bool = False`: Print Code 39 (and Code 32) text between its start and stop asterisks.
- `damage: float | None = None`: Share (0-1) of the symbol area damaged; for `"cells"`, of cells flipped.
- `damage_kind: DamageKind | None = None`: What the damage looks like; `"dropout"` gives thermal printhead streaks.
- `damage_mix: tuple[float, float, float, float, float, float] | None = None`: Weights of the kinds of `"mixed"` damage, six numbers >= 0, not all zero:
  scratches, scuffs, voids, blots, dropout, tears (default 3, 2, 2.6, 1.4, 0.7,
  0.3; tears only appear with `damage` of 0.08 and more).
- `occluders: Sequence[Occluder] | None = None`: Exactly these occluders.
- `halftone: float | None = None`: 0-10: halftone screen period in modules (0 = solid ink).
- `halftone_angles: tuple[float, float, float, float] | None = None`: Screen angles in degrees of the black, cyan, magenta and yellow screens
  (default 15, 75, 0, 45).
- `screen: float | None = None`: 0-10: shown on a display, pixel pitch in modules (0 = printed).
- `specular: Specular | None = None`: Glossy stripe; see `Specular`.
- `side_shade: float | None = None`: 0-1: how much the dark sides of a curved label are shaded (default 0.3).
- `samples: int | None = None`: 1-8: samples per pixel and side for anti-aliasing (default 3).
- `grain: float | None = None`: 0-1: paper grain, mottling and fibres of the label (needs a label).
- `rough_edges: float | None = None`: 0-1: ragged ink edges, ink bleeding and breaking along the paper's fibres.
- `fade: float | None = None`: 0-1: faded, uneven ink in soft patches and mottles.
- `bottle: str | Bottle | None = None`: Opaque bottle color `RRGGBB`, or a `Bottle` with its proportions, drawn
  around the label; needs a `curve` of at least 1.
- `options: SymbolOptions = field(default_factory=SymbolOptions)`: Encoder options (`SymbolOptions`).

### tapirscan.write.CodeTruth

```python
class CodeTruth
```

Ground truth of one code in a scene; corners are TL, TR, BR, BL in pixels.

`corners` and `outline` bound the bars or modules at their nominal size:
printed text and longer guard bars lie outside them. `printed` is the
printed line as `EncodedSymbol.printed`, empty without `human_readable`.

`margin` is the readability margin of the weakest intact module, sampled
on the final image at the module centre (1 clean, 0 on the threshold,
negative wrong; linear codes: best of five scan lines; -1 when nothing is
visible), `margin_p5` its 5th percentile, `errors` the share of module
centres on the wrong side (damage and occlusion included), `contrast`
the mean light minus mean dark level in 8-bit levels and `visible` the
share (0-1) of module centres on the canvas and facing the camera.

`outline` follows curve, warp and crumple: 64 points clockwise from the
top-left corner, 16 per edge (corners are points 0, 16, 32 and 48).
`covered` is the share (0-1) of the symbol under occluders where they are
at least half opaque (stickers, fingers, dirt, dense parts of tape); it is
set even when a linear code keeps a clean scan line and `errors` is 0.

Fields:

- `format: WriteFormat`: Format of the code.
- `text: str`: Text a scanner should return.
- `printed: str`: Printed line, empty without `human_readable`.
- `corners: tuple[tuple[float, float], ...]`: Symbol corners in output pixels: top-left, top-right, bottom-right,
  bottom-left.
- `outline: tuple[tuple[float, float], ...]`: 64 points in pixels, clockwise from the top-left corner, following curve,
  warp and crumple.
- `covered: float`: Share (0-1) of the symbol under occluders that are at least half opaque.
- `module_size: float`: Smallest module size in pixels after distortion.
- `element_px: float`: Smallest bar or cell in pixels after print growth and downsampling.
- `mirrored: bool`: Whether the code was drawn mirrored.
- `inverted: bool`: Whether the code was drawn light on dark.
- `margin: float`: Readability margin of the weakest intact module: 1 clean, 0 on the threshold,
  negative wrong, -1 when nothing is visible.
- `margin_p5: float`: 5th percentile of the readability margin.
- `errors: float`: Share of module centres on the wrong side, damage and occlusion included.
- `contrast: float`: Mean light minus mean dark level, in 8-bit levels.
- `visible: float`: Share (0-1) of module centres on the canvas and facing the camera.

### tapirscan.write.EncodedSymbol

```python
class EncodedSymbol
```

Module grid without the quiet zone; `modules` holds one byte per module.

`text` is what a reader returns. `printed` is the human-readable text
drawn with `human_readable`, which can differ: GS1 application identifiers
in parentheses, groups separated by spaces; empty for symbols without a
printed line. `quiet_zone` is the format's, without printed text.

Fields:

- `format: WriteFormat`: Format of the symbol.
- `text: str`: Text a reader returns.
- `printed: str`: Human-readable text drawn with `human_readable`; empty for symbols without a
  printed line.
- `kind: Literal['matrix', 'linear', 'four_state', 'hexagonal', 'dots']`: Symbol family.
- `grid_width: int`: Width of the module grid in modules.
- `grid_height: int`: Height of the module grid in modules.
- `modules_wide: float`: Symbol width in modules; fractional for MaxiCode hexagons.
- `modules_high: float`: Symbol height in modules; fractional for MaxiCode hexagons.
- `quiet_zone: tuple[int, int, int, int]`: Quiet zone the format needs, in modules on four sides, without printed text.
- `modules: bytes = field(repr=False)`: One byte per module, row by row; 1 is dark.
- `variant: Variant | None = None`: Application variant that was set, or None.

#### EncodedSymbol.grid

```python
def grid() -> list[bytes]
```

Split the grid into rows of `grid_width` bytes; 1 is dark.

### tapirscan.write.Glare

```python
class Glare(TypedDict)
```

One bright spot; all fields are required.

Fields:

- `strength: float`: 0-1: share of the way each pixel at the spot's centre goes to white.
- `x: float`: 0-1: centre across the canvas width (0 left edge, 1 right edge).
- `y: float`: 0-1: centre down the canvas height (0 top edge, 1 bottom edge).
- `radius: float`: 0.01-1: radius where the spot has fallen to 1/e of its strength, as a
  share of the canvas's shorter side.

### tapirscan.write.ImageBackground

```python
class ImageBackground(TypedDict)
```

A caller-supplied image, scaled to cover the scene.

Fields:

- `type: Literal['image']`: Discriminator; always "image".
- `image: Any`: A `WrittenImage`, a `uint8` NumPy array (H x W, H x W x 3 or 4) or a
  Pillow image, scaled to cover.

### tapirscan.write.Logo

```python
class Logo
```

A picture drawn over the middle of a QR Code, as raw RGBA pixels.

`size` is the share of the symbol's width it covers (default 0.2) and
`margin` the clear space around it in modules (default 1); `round`
cuts it to a circle. The writer rejects a logo that would hide function
patterns or too much of the error correction.

Fields:

- `width: int`: Width of the picture in pixels.
- `height: int`: Height of the picture in pixels.
- `data: bytes | bytearray | memoryview = field(repr=False)`: Raw RGBA pixels, row by row.
- `size: float | None = None`: Share of the symbol's width the logo covers; None means 0.2.
- `margin: float | None = None`: Clear space around the logo in modules; None means 1.
- `round: bool = False`: Cut the logo to a circle.

#### Logo.from_image

```python
def from_image(img: WrittenImage, **options: Any = {}) -> Logo
```

Use an RGBA `WrittenImage` (`channels=4`) as the logo.

### tapirscan.write.Occluder

```python
class Occluder(TypedDict)
```

One thing in front of a code, placed exactly.

Fields:

- `kind: OccluderKind`: What covers the code.
- `at: tuple[float, float]`: In shares of the symbol ((0, 0) its top left, (1, 1) its bottom right),
  each -5 to 5: sticker, tape and dirt are centred there, a finger reaches in
  from the nearest label edge with its tip there.
- `size: NotRequired[float]`: 0.1-5: size factor on its usual size (default 1).

### tapirscan.write.RandomCode

```python
class RandomCode(Code)
```

A code whose open options `random_scene` draws from the seed.

Fields left unset are drawn as `"auto"` at `random` strength (each is
only used some of the time, see `docs/GENERATING_BARCODES.md`); a number
pins an option and a `(lo, hi)` range draws from it. The drawn values come
back as an exact `Code` in `RandomScene`; `rotate` is never drawn.

Fields:

- `tilt: tuple[Draw, Draw] | None = None`: Yaw and pitch in degrees; auto: 70 % of the codes get -40 to 40 each.
- `curve: Draw | None = None`: Auto: 30 % of the codes get 0 to 60.
- `warp: Draw | None = None`: Auto: 30 %: 0 to 1.5.
- `crumple: Draw | None = None`: Auto: 15 %: 0.3 to 2.
- `contrast: Draw | None = None`: Auto: 50 %: 1 minus 0 to 0.6.
- `print_growth: Draw | None = None`: Auto: 50 %: -0.25 to 0.25.
- `damage: Draw | None = None`: Auto: 20 %: 0 to 0.06.
- `specular: RandomSpecular | None = None`: Auto: 30 % get a stripe of strength 0.3 to 0.9, position -0.6 to 0.6,
  width 0.16 to 0.4; each field can be pinned or ranged.
- `occluders: Draw | Sequence[Occluder] | None = None`: A list places exactly those occluders (nothing more is drawn); a number or
  range of 0-20 draws that many (kind `occluder_kind`); auto draws one with 15 %.
- `occluder_kind: OccluderKind | None = None`: Kind of the drawn occluders; mixed when unset.
- `occluder_size: float | None = None`: 0.1-5: size factor of the drawn occluders (default 1).
- `off_canvas: float | None = None`: Share (0-1) of a randomly placed code's width and height allowed off canvas.
- `random: float | None = None`: 0-1: strength of this code's auto draws (default: the scene's); 0 draws
  nothing.

### tapirscan.write.RandomScene

```python
class RandomScene
```

The exact scene `random_scene` drew: what it drew is all in these fields.

`render` (or `scene` with the same fields) gives the same image every time,
on any binding.

Fields:

- `width: int`: Canvas width in pixels.
- `height: int`: Canvas height in pixels.
- `seed: int`: Seed the scene was drawn from.
- `channels: Literal[1, 4]`: 1 (gray) or 4 (RGBA).
- `codes: tuple[Code, ...]`: Every code with all its drawn options as exact values.
- `effects: SceneEffects`: The whole-image effects, the ones you gave and the drawn ones.
- `background: SceneBackground | None = None`: Scene background; None draws a plain white canvas.
- `decoys: int = 0`: Number of decoy patches, places where a reader should find nothing.

#### RandomScene.render

```python
def render() -> Scene
```

Draw the scene exactly as stored.

### tapirscan.write.RandomSpecular

```python
class RandomSpecular(TypedDict)
```

A glossy stripe whose fields are `Draw` values (`"auto"` when omitted).

Fields:

- `strength: Draw`: Strength of the stripe; see `Specular.strength`.
- `position: Draw`: Position of the stripe; see `Specular.position`.
- `width: Draw`: Width of the stripe; see `Specular.width`.

### tapirscan.write.RenderOptions

```python
class RenderOptions(SymbolOptions)
```

Encoder options plus drawing: colors are hex `RRGGBB` or `RRGGBBAA`.

Gray images use the luma of the color and ignore alpha.

Fields:

- `module_size: float`: Pixels per module, above 0 (default 4); fractional sizes are anti-aliased.
- `module_mm: float`: Physical size of a module in millimetres; needs `dpi` and gives a module
  of `module_mm / 25.4 * dpi` pixels. An error together with `module_size`,
  `width` or `height`. The SVG then also gets its physical width and height
  in millimetres (the `viewBox` stays in pixels).
- `dpi: float`: Pixels per inch for `module_mm`; an error without it.
- `width: int`: Exact width in pixels of the final image, after `rotate`. With only one
  of `width` and `height` the other follows the symbol's aspect ratio. With
  both, a linear code at a quarter-turn rotation gets the module size from
  `width` and bars that fill the remaining height (less text and guard bar
  extension); any other symbol or angle is drawn as large as fits with square
  modules and centred, and the rest of the image is `background`. `padding`
  counts towards it. An error together with `module_size`, `module_mm` or
  `bar_height`, and when the module size would be under 1 pixel (turn a
  tall, narrow request with `rotate`).
- `height: int`: Exact height in pixels of the final image; see `width`.
- `snap: bool`: With `width` or `height`: use a whole number of pixels per module
  (rounded down, from 1).
- `padding: Padding`: Pixels of background colour around the finished image, one whole number or
  `(left, right, top, bottom)`: outside the quiet zone, which is in modules,
  and after `rotate`, so left is the left of the image. `width` and
  `height` include it.
- `quiet_zone: QuietZone`: Quiet zone in modules, one whole number or `(left, right, top, bottom)`.
- `bar_height: float`: Bar height in modules for linear codes.
- `human_readable: bool`: Draw `EncodedSymbol.printed`: the retail layout for EAN, UPC and their
  add-ons, one line below the bars for other linear codes. Other symbols have
  none. The quiet zone grows to hold the text.
- `guard_bars: bool | None`: Longer guard bars on EAN and UPC codes; unset means on.
- `asterisks: bool`: Print Code 39 (and Code 32) text between its start and stop asterisks.
- `rotate: float`: Clockwise degrees; the canvas grows to fit, corners use `background`.
- `foreground: str`: Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`).
- `background: str`: Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`).
- `module_shape: ModuleShape`: QR Code only: shape of the data modules (default `"square"`). A style
  other than the default needs a foreground/background contrast of at least
  3:1.
- `eye_shape: EyeShape`: QR Code only: shape of the finder patterns (default `"square"`).
  `"square"` is the only shape every reader handles. `"rounded"` and
  `"circle"` are read by Tapirscan, zxing-cpp and zbar but not by OpenCV's
  detectors: use them only when you know the readers.
- `swiss_cross: bool`: Variant `"SwissQR"` only: draw the Swiss cross (7/46 of the code's side) in
  the middle; not with a `logo`.
- `eye_color: str`: QR Code only: hex color of the finder patterns (default `foreground`);
  at least 3:1 against `background`.
- `logo: Logo | Mapping[str, Any]`: QR Code only: a picture in the middle, as `Logo` or a dict with the same
  keys. Makes the error correction level H unless `ecc` is given.

### tapirscan.write.Scene

```python
class Scene
```

A synthetic image and the codes in it.

Fields:

- `image: WrittenImage`: RGBA with a real alpha channel on a transparent background; see `flatten`.
- `codes: tuple[CodeTruth, ...]`: Ground truth of each code in the scene.
- `decoys: tuple[tuple[tuple[float, float], ...], ...] = ()`: Corners of each decoy patch: places where a reader should find nothing.

### tapirscan.write.SceneEffects

```python
class SceneEffects(TypedDict)
```

Whole-image camera and print effects; 0 or absent means off.

Ranges are inclusive; `scene` raises `WriteError` for values outside them.

Fields:

- `gradient: float`: 0-1: uneven illumination, a linear brightness ramp that keeps the mean.
- `gradient_angle: float`: Direction in degrees in which the gradient gets brighter: 0 towards the
  right, 90 towards the bottom (default 0).
- `vignette: float`: 0-1: darkening towards the corners.
- `shadow: float`: 0-1: a soft-edged shadow across part of the image.
- `shadow_angle: float`: Direction in degrees in which the shadow lies: 0 the right side is dark,
  90 the bottom (default 0).
- `shadow_offset: float`: -0.5 to 0.5: the shadow's edge from the canvas centre along
  `shadow_angle`, as a share of the shorter side (default 0).
- `shadow_softness: float`: 0.001-1: width of the shadow's edge as a share of the shorter side
  (default 0.08).
- `glare: Glare`: One bright spot; see `Glare`.
- `defocus: float`: 0-50: defocus blur radius in pixels.
- `blur: float`: 0-50: Gaussian blur sigma in pixels.
- `motion_blur: float`: 0-200: linear motion blur length in pixels.
- `motion_angle: float`: Direction of the motion blur in degrees (any finite angle).
- `downsample: float`: 0, or 1-16: resolution is divided by this factor and scaled back up.
- `noise: float`: 0-255: Gaussian sensor noise sigma in 8-bit levels.
- `shot_noise: float`: 0-100: signal-dependent noise sigma at full white in 8-bit levels.
- `salt_pepper: float`: 0-1: share of pixels hit by impulse noise, one channel with a little spread.
- `gamma: float`: 0 (off), or 0.1-10: gamma applied to the final tones (above 1 darkens).
- `jpeg_quality: int`: 1-100, or 0 for none: JPEG-like block quantisation, 4:2:0 chroma on color.
- `chromatic: float`: 0-50: red/blue shift in pixels at the corners (color scenes only).
- `warmth: float`: -1 to 1: white balance warmth, red gains and blue loses 0.3 x warmth of its
  level (negative: cool; color scenes only).
- `tint: float`: -1 to 1: white balance tint, green gains 0.1 x tint of its level (negative:
  magenta; color scenes only).

### tapirscan.write.SolidBackground

```python
class SolidBackground(TypedDict)
```

One color, `RRGGBB` or `RRGGBBAA`.

Fields:

- `type: Literal['solid']`: Discriminator; always "solid".
- `color: str`: Color, `RRGGBB` or `RRGGBBAA`.

### tapirscan.write.Specular

```python
class Specular(TypedDict)
```

A glossy stripe; all fields are required.

Fields:

- `strength: float`: 0-1: how far the stripe washes ink out towards white.
- `position: float`: -1 to 1: where it sits across the label, as a share of the half label
  width from the middle (-1 left edge, 1 right edge). On a flat label it is a
  straight band; on a curved label (`curve`) the same share of the surface
  angle `curve`, so the stripe runs along the bottle that far round.
- `width: float`: 0.01-2: half width where the stripe has fallen to 1/e, in the units of
  `position`.

### tapirscan.write.SymbolOptions

```python
class SymbolOptions(TypedDict)
```

Encoder options.

Ranges, and for `ecc`, `rows` and `columns` the unit, depend on the
format; an option the format (or variant) does not use raises
`WriteError` instead of being ignored.

`ecc`: QR 0-3 (L, M, Q, H), Micro QR 0-2, rMQR 1 (M) or 3 (H), PDF417 0-8,
Aztec minimum check-word percentage, Han Xin 1-4. `version`: QR 1-40,
Micro QR 1-4, Han Xin 1-84. `layers`: Aztec 1-4 compact, 1-32 full.
`rows`/`columns`: PDF417 3-90 x 1-30 and MicroPDF417 4-44 x 1-4 codewords,
Data Matrix and rMQR in modules; `columns` is also DotCode width in dots
and DataBar Expanded segments per row. `mask`: QR 0-7, Micro QR 0-3,
Han Xin 0-3, DotCode 0-7. `mode`: MaxiCode 2-6. `check_digits`: Code 39,
ITF, Codabar, Industrial/IATA/Matrix/Datalogic 2 of 5 take 0 or 1,
Code 11 0-2.
`structured_append`: (index from 1, count, file id); the id is the QR
parity 0-255 or the Data Matrix/PDF417/Aztec file id, 0 for MaxiCode and
DotCode.

Fields:

- `ecc: int`: Error correction: QR 0-3 (L-H), Micro QR 0-2, rMQR 1 (M) or 3 (H), PDF417 0-8,
  Aztec minimum check-word percentage, Han Xin 1-4.
- `version: int`: QR 1-40, Micro QR 1-4, Han Xin 1-84.
- `layers: int`: Aztec: 1-4 layers compact, 1-32 full.
- `rows: int`: PDF417 3-90 and MicroPDF417 4-44 codewords; Data Matrix and rMQR in modules.
- `columns: int`: PDF417 1-30 and MicroPDF417 1-4 codewords; Data Matrix and rMQR in modules;
  DotCode width in dots; DataBar Expanded segments per row.
- `mask: int`: QR 0-7, Micro QR 0-3, Han Xin 0-3, DotCode 0-7.
- `eci: int`: ECI value; QR, rMQR, Data Matrix, PDF417, MicroPDF417, Aztec, MaxiCode,
  Han Xin and DotCode.
- `gs1: bool`: Encode as GS1: Code 128, QR, rMQR, Data Matrix, Aztec, DotCode.
- `gs1_strict: bool`: With `gs1`: also check application identifier lengths, dates and check digits.
- `shape: Literal['auto', 'square', 'rectangular']`: Data Matrix: `"auto"`, `"square"` or `"rectangular"`.
- `dmre: bool`: Data Matrix: allow the rectangular DMRE sizes.
- `compact: bool`: Aztec: compact form (1-4 layers) instead of full range.
- `mode: int`: MaxiCode mode, 2-6.
- `check_digits: int`: Check digits: 0 or 1 for Code 39, ITF, Codabar and the 2 of 5 formats;
  0-2 for Code 11 (default 2).
- `add_on: str`: EAN/UPC supplement; EAN-13, UPC-A, EAN-8, UPC-E.
- `reader_init: bool`: Reader-initialization flag; Code 128, Data Matrix, PDF417, Aztec, MaxiCode,
  DotCode.
- `structured_append: tuple[int, int, int]`: Multipart position `(index from 1, count, file id)`; the id is the QR parity
  0-255 or the Data Matrix/PDF417/Aztec file id, 0 for MaxiCode and DotCode.
- `primary: str`: MaxiCode primary message.
- `multibyte: bool`: Read the payload as Shift JIS (QR, Micro QR, rMQR) or GB 18030 (Han Xin).
- `composite: str`: GS1 Composite 2D component; EAN/UPC, every DataBar and GS1-128.
- `composite_type: int`: GS1-128 Composite type: 1 = CC-A, 2 = CC-B, 3 = CC-C.
- `variant: Variant`: Application variant of the base format.
- `bearer: int`: ITF bearer box width in modules (ITF-14: 5).

### tapirscan.write.TextureBackground

```python
class TextureBackground(TypedDict)
```

A color modulated by smooth noise; `amount` 0-1 is the depth.

Fields:

- `type: Literal['texture']`: Discriminator; always "texture".
- `color: str`: Base color, `RRGGBB` or `RRGGBBAA`.
- `amount: float`: 0-1: depth of the noise modulation.

### tapirscan.write.TransparentBackground

```python
class TransparentBackground(TypedDict)
```

No background: an RGBA image with a real alpha channel, also for gray scenes.

Fields:

- `type: Literal['transparent']`: Discriminator; always "transparent".

### tapirscan.write.VerifyContrast

```python
class VerifyContrast
```

WCAG contrast ratios (1 to 21), transparent colors taken over white.

Fields:

- `foreground: float`: Contrast ratio of the foreground against the background.
- `eye: float`: Contrast ratio of the finder-pattern color against the background.

### tapirscan.write.VerifyFailure

```python
class VerifyFailure(TypedDict)
```

One render the scanner did not read back as the encoded text.

Fields:

- `module_size: float`: Module size in pixels of the failed render.
- `rotate: float`: Rotation in degrees of the failed render.
- `blur: bool`: Whether the failed render was blurred.
- `reason: str`: `"not decoded"`, or `read '<text>'` when it read something else.

### tapirscan.write.VerifyOptions

```python
class VerifyOptions(SymbolOptions)
```

Encoder and drawing options for `verify`.

The ones that set the scale (`module_size`, `module_mm`, `dpi`,
`width`, `height`, `snap` and `rotate`) are chosen by `verify`.

Fields:

- `padding: Padding`: Pixels of background colour around the image, one whole number or
  `(left, right, top, bottom)`.
- `quiet_zone: QuietZone`: Quiet zone in modules, one whole number or `(left, right, top, bottom)`.
- `bar_height: float`: Bar height in modules for linear codes.
- `human_readable: bool`: Draw the human-readable text.
- `guard_bars: bool | None`: Longer guard bars on EAN and UPC codes; unset means on.
- `asterisks: bool`: Print Code 39 (and Code 32) text between its start and stop asterisks.
- `foreground: str`: Color of the dark modules, `RRGGBB` or `RRGGBBAA` (default `000000`).
- `background: str`: Color of the light areas, `RRGGBB` or `RRGGBBAA` (default `ffffff`).
- `module_shape: ModuleShape`: QR Code only: shape of the data modules.
- `eye_shape: EyeShape`: QR Code only: shape of the finder patterns.
- `eye_color: str`: QR Code only: hex color of the finder patterns (default `foreground`).
- `logo: Logo | Mapping[str, Any]`: QR Code only: a picture in the middle, as `Logo` or a dict with the same keys.

### tapirscan.write.VerifyResult

```python
class VerifyResult
```

What `verify` found: `ok` when every try decoded to the encoded text.

Fields:

- `ok: bool`: True when every try decoded to the encoded text.
- `passed: int`: Number of renders that decoded to the encoded text.
- `tried: int`: Number of renders tried.
- `failures: list[VerifyFailure]`: The renders that did not decode to the encoded text.
- `contrast: VerifyContrast`: Contrast ratios of the foreground and the finder patterns.
- `warnings: list[str]`: Things a pass does not prove, e.g. rounded or circle eyes that OpenCV-based
  readers do not read (`verify` only tries the Tapirscan scanner).

### tapirscan.write.WrittenImage

```python
class WrittenImage
```

Gray (1 channel) or RGBA (4 channels) pixels, row by row.

`img.save("code.png")` writes a PNG; Jupyter shows the image inline.
`img.to_numpy()` and `img.to_pil()` convert when NumPy or Pillow is
installed (other formats such as JPEG go through Pillow).

Fields:

- `width: int`: Width in pixels.
- `height: int`: Height in pixels.
- `channels: Literal[1, 4]`: 1 (gray) or 4 (RGBA).
- `data: bytes = field(repr=False)`: Pixel bytes, row by row.

#### WrittenImage.png

```python
def png() -> bytes
```

Lossless PNG file bytes.

#### WrittenImage.save

```python
def save(path: str | os.PathLike[str]) -> None
```

Write a PNG file (any extension). Use `to_pil().save` for JPEG etc.

#### WrittenImage.to_numpy

```python
def to_numpy() -> Any
```

`uint8` array of shape (height, width) or (height, width, 4).

#### WrittenImage.to_pil

```python
def to_pil() -> Any
```

Pillow image in mode `L` or `RGBA`.

#### WrittenImage.flatten

```python
def flatten(background: str = 'ffffff') -> WrittenImage
```

Composite over an opaque `background` (`RRGGBB`), with alpha 255.

The scanner ignores alpha, except of Pillow images, so flatten a
transparent render (a transparent scene, or a `background` with alpha)
before reading it.
Gray and fully opaque images are returned as they are.

#### WrittenImage.pixel_image

```python
def pixel_image() -> PixelImage
```

Scanner input: `tapirscan.scan(img.pixel_image())`.

Transparent pixels are composited over white; use `flatten` first for
another color.

### tapirscan.write.WriteError

```python
class WriteError(code: WriteErrorCode, message: str) -> None
```

A payload or option the writer rejects, from the library or this binding.

Fields:

- `code: WriteErrorCode`: Stable error code shared with JavaScript.

### tapirscan.write.DamageKind

```python
DamageKind = Literal['mixed', 'scratches', 'scuffs', 'voids', 'blots', 'dropout', 'tears', 'cells']
```

What print damage looks like; `"mixed"` (default) is a worn label with
rare tears, `"cells"` flips independent module cells.

### tapirscan.write.Draw

```python
Draw = float | Literal['auto'] | tuple[float, float]
```

An open option of a random scene: a number is used as it is; `"auto"` (the
default) draws it at the code's strength from the option's usual range; a
`(lo, hi)` pair draws uniformly from that range at any strength.

### tapirscan.write.EyeShape

```python
EyeShape = Literal['square', 'rounded', 'circle']
```

Finder pattern (eye) shape of a QR Code.

### tapirscan.write.GradientBackground

```python
GradientBackground = TypedDict('GradientBackground', {'type': Literal['gradient'], 'from': str, 'to': str, 'angle': float}, total=False)
```

A linear blend from `from` to `to` along `angle` degrees (0 towards the
right, 90 towards the bottom; default 0).

### tapirscan.write.ModuleShape

```python
ModuleShape = Literal['square', 'rounded', 'dots']
```

Data module shape of a QR Code; `"square"` is the plain code.

### tapirscan.write.OccluderKind

```python
OccluderKind = Literal['sticker', 'tape', 'finger', 'dirt']
```

What covers a code.

### tapirscan.write.SceneBackground

```python
SceneBackground = SolidBackground | GradientBackground | TextureBackground | ClutterBackground | TransparentBackground | ImageBackground
```

Scene background, as in JavaScript; colors are `RRGGBB` or `RRGGBBAA`
(an alpha below `ff` needs `channels=4`).

### tapirscan.write.Variant

```python
Variant = Literal['ITF14', 'Leitcode', 'Identcode', 'LOGMARS', 'VIN', 'UPUS10', 'HIBC', 'DPD', 'SSCC18', 'EAN14', 'UPNQR', 'SwissQR', 'EPCQR', 'Mailmark2D', 'Truncated', 'Stacked', 'StackedOmni', 'Rune']
```

### tapirscan.write.WRITE_FORMATS

```python
WRITE_FORMATS: tuple[WriteFormat, ...] = ('EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF', 'Codabar', 'Code93', 'QRCode', 'DataMatrix', 'PDF417', 'Aztec', 'DataBar', 'DataBarExpanded', 'MaxiCode', 'Code32', 'PZN', 'MSIPlessey', 'Industrial25', 'Pharmacode', 'DataBarLimited', 'MicroQRCode', 'Code39Extended', 'IATA25', 'Matrix25', 'Datalogic25', 'Telepen', 'TelepenNumeric', 'MicroPDF417', 'RMQRCode', 'RM4SCC', 'KIX', 'AustraliaPost', 'JapanPost', 'IntelligentMail', 'HanXin', 'DotCode', 'Mailmark', 'Code11', 'DXFilmEdge', 'KoreaPost', 'POSTNET', 'PLANET')
```

### tapirscan.write.WriteErrorCode

```python
WriteErrorCode: TypeAlias = Literal['invalid_data', 'data_too_long', 'invalid_option', 'unsupported', 'internal']
```

### tapirscan.write.WriteFormat

```python
WriteFormat: TypeAlias = Literal['EAN13', 'UPCA', 'EAN8', 'UPCE', 'Code128', 'Code39', 'ITF', 'Codabar', 'Code93', 'QRCode', 'DataMatrix', 'PDF417', 'Aztec', 'DataBar', 'DataBarExpanded', 'MaxiCode', 'Code32', 'PZN', 'MSIPlessey', 'Industrial25', 'Pharmacode', 'DataBarLimited', 'MicroQRCode', 'Code39Extended', 'IATA25', 'Matrix25', 'Datalogic25', 'Telepen', 'TelepenNumeric', 'MicroPDF417', 'RMQRCode', 'RM4SCC', 'KIX', 'AustraliaPost', 'JapanPost', 'IntelligentMail', 'HanXin', 'DotCode', 'Mailmark', 'Code11', 'DXFilmEdge', 'KoreaPost', 'POSTNET', 'PLANET']
```

## tapirscan.write.payload

Builders for structured QR code payloads.

**Functions:** `epc`, `event`, `geo`, `mailto`, `matmsg`, `mecard`, `sms`, `swiss_qr`, `tel`, `upn_qr`, `url`, `vcard`, `wifi`

**Classes:** `PostalAddress`, `SwissParty`, `Typed`

**Types and constants:** `AddressType`, `EmailType`, `PhoneType`

### tapirscan.write.payload.epc

```python
def epc(
    *,
    name: str,
    iban: str,
    bic: str | None = None,
    amount: Number | None = None,
    purpose: str | None = None,
    reference: str | None = None,
    text: str | None = None,
    information: str | None = None,
) -> str
```

EPC069-12 SEPA credit transfer (Girocode); encode with `variant="EPCQR"`.

The IBAN is checked (mod 97), the amount is 0.01 to 999999999.99 euros,
`reference` (an ISO 11649 `RF` reference is checked) excludes `text`.

### tapirscan.write.payload.event

```python
def event(
    *,
    summary: str,
    start: str,
    end: str | None = None,
    duration: str | None = None,
    location: str | None = None,
    description: str | None = None,
    organizer: str | None = None,
    url: str | None = None,
    uid: str | None = None,
    timestamp: str | None = None,
) -> str
```

Build a `VEVENT` in a `VCALENDAR` (RFC 5545).

Dates are `YYYY-MM-DD` (all day), `YYYY-MM-DDTHH:MM[:SS]Z` (UTC) or the same
without `Z` (floating); `end` is after `start` and of the same kind.
`duration` (ISO 8601, `PT1H30M`) excludes `end`.

### tapirscan.write.payload.geo

```python
def geo(
    *,
    latitude: Number,
    longitude: Number,
    altitude: Number | None = None,
    query: str | None = None,
) -> str
```

Build `geo:` (RFC 5870).

Latitude -90..90, longitude -180..180, altitude in metres.

### tapirscan.write.payload.mailto

```python
def mailto(
    *,
    to: str | Sequence[str],
    cc: str | Sequence[str] | None = None,
    bcc: str | Sequence[str] | None = None,
    subject: str | None = None,
    body: str | None = None,
) -> str
```

`mailto:` (RFC 6068). Line breaks in `body` are written as `%0D%0A`.

### tapirscan.write.payload.matmsg

```python
def matmsg(*, to: str, subject: str | None = None, body: str | None = None) -> str
```

Build the Japanese `MATMSG:` email format.

### tapirscan.write.payload.mecard

```python
def mecard(
    *,
    first_name: str | None = None,
    last_name: str | None = None,
    nickname: str | None = None,
    organization: str | None = None,
    title: str | None = None,
    phones: Sequence[str] | None = None,
    emails: Sequence[str] | None = None,
    urls: Sequence[str] | None = None,
    address: PostalAddress | None = None,
    note: str | None = None,
    birthday: str | None = None,
) -> str
```

Build a MECARD (compact Japanese contact format).

Phone numbers: digits and `+-.()/*# ` only.

### tapirscan.write.payload.sms

```python
def sms(
    *,
    number: str | Sequence[str],
    message: str | None = None,
    format: Literal['smsto', 'sms'] | None = None,
) -> str
```

Build `SMSTO:` (default) or RFC 5724 `sms:`.

Several numbers need `format="sms"`.

### tapirscan.write.payload.swiss_qr

```python
def swiss_qr(
    *,
    iban: str,
    creditor: SwissParty,
    currency: Literal['CHF', 'EUR'],
    debtor: SwissParty | None = None,
    amount: Number | None = None,
    reference_type: Literal['QRR', 'SCOR', 'NON'] | None = None,
    reference: str | None = None,
    message: str | None = None,
    billing_information: str | None = None,
    alternative_scheme: str | Sequence[str] | None = None,
) -> str
```

Build a Swiss QR bill (SPC 0200); encode with `variant="SwissQR"`.

The Swiss cross is a drawing option, not a parameter here: pass
`swiss_cross=True` (with `variant="SwissQR"`) to `svg` or
`image`.

`reference_type` is derived from `reference` when absent; a QR-IBAN needs a
QRR reference and `currency="CHF"`. `debtor` is all of it or none. The amount
is 0.01 to 999999999.99 without leading zeros (`0.00` is only for the "DO NOT USE
FOR PAYMENT" notice, guidelines 4.4, which is not checked). Parties give either
structured fields or `line1` and `line2` (combined address type K, removed in
guidelines v2.4: still accepted to reproduce existing bills, but a bank may reject
it).

### tapirscan.write.payload.tel

```python
def tel(number: str) -> str
```

`tel:` and a number of digits and `+-.()/*# `.

### tapirscan.write.payload.upn_qr

```python
def upn_qr(
    *,
    iban: str,
    creditor_name: str,
    creditor_town: str,
    creditor_street: str | None = None,
    payer_iban: str | None = None,
    deposit: bool | None = None,
    withdrawal: bool | None = None,
    payer_reference: str | None = None,
    payer_name: str | None = None,
    payer_street: str | None = None,
    payer_town: str | None = None,
    amount: Number | None = None,
    payment_date: str | None = None,
    urgent: bool | None = None,
    purpose_code: str | None = None,
    purpose: str | None = None,
    due_date: str | None = None,
    reference: str | None = None,
) -> str
```

UPN QR, the Slovenian payment order; encode with `variant="UPNQR"`.

Layout and control sum follow the ZBS technical standard; no byte-exact specimen
of a whole payload was available to test against. Dates are `DD.MM.YYYY`;
`reference` (and `payer_reference`) is the model and the number together, at
most 26 characters and no spaces, e.g. `SI121234-5-67890`. Names, addresses and
`purpose` may not start or end with a space.

### tapirscan.write.payload.url

```python
def url(url: str) -> str
```

Return a web address or other URI after checking it.

### tapirscan.write.payload.vcard

```python
def vcard(
    *,
    first_name: str | None = None,
    last_name: str | None = None,
    middle_name: str | None = None,
    prefix: str | None = None,
    suffix: str | None = None,
    full_name: str | None = None,
    nickname: str | None = None,
    organization: str | None = None,
    title: str | None = None,
    phones: Sequence[str | Typed] | None = None,
    emails: Sequence[str | Typed] | None = None,
    urls: Sequence[str] | None = None,
    address: PostalAddress | None = None,
    note: str | None = None,
    birthday: str | None = None,
) -> str
```

Build a vCard 3.0 (lines end CRLF). `birthday` is `YYYY-MM-DD`.

### tapirscan.write.payload.wifi

```python
def wifi(
    *,
    ssid: str,
    password: str | None = None,
    security: Literal['WPA', 'WEP', 'SAE', 'nopass'] | None = None,
    hidden: bool | None = None,
) -> str
```

Wi-Fi login (`WIFI:T:WPA;S:name;P:password;;`).

`security` defaults to `"WPA"` with a password and `"nopass"` without.
A WPA password is 8 to 63 bytes of UTF-8 (or 64 hex digits), a SAE password 1 to
128 bytes, a WEP key 5 or 13 ASCII characters (or 10 or 26 hex digits). An SSID or
password made only of hex digits is quoted so readers keep it as text; that follows
the ZXing convention and is not verified on real Android or iOS devices.

### tapirscan.write.payload.PostalAddress

```python
class PostalAddress(TypedDict)
```

A contact's postal address; vCard also takes `type`.

Fields:

- `street: str`: Street.
- `city: str`: City.
- `region: str`: Region.
- `postal_code: str`: Postal code.
- `country: str`: Country.
- `type: AddressType | Sequence[AddressType]`: vCard TYPE parameter or parameters.

### tapirscan.write.payload.SwissParty

```python
class SwissParty(TypedDict)
```

A Swiss QR bill party: structured fields or combined `line1`, `line2`.

Fields:

- `name: str`: Name of the party.
- `street: str`: Street.
- `building_number: str`: Building number.
- `postal_code: str`: Postal code.
- `town: str`: Town.
- `line1: str`: Combined address line 1, instead of the structured fields.
- `line2: str`: Combined address line 2, instead of the structured fields.
- `country: str`: Country.

### tapirscan.write.payload.Typed

```python
class Typed(TypedDict)
```

A vCard phone number or email address with TYPE parameters.

Fields:

- `value: str`: The phone number or email address.
- `type: NotRequired[str | Sequence[str]]`: TYPE parameter or parameters.

### tapirscan.write.payload.AddressType

```python
AddressType = Literal['DOM', 'INTL', 'POSTAL', 'PARCEL', 'HOME', 'WORK', 'PREF']
```

### tapirscan.write.payload.EmailType

```python
EmailType = Literal['INTERNET', 'HOME', 'WORK', 'PREF', 'X400']
```

### tapirscan.write.payload.PhoneType

```python
PhoneType = Literal['HOME', 'WORK', 'CELL', 'FAX', 'VOICE', 'PAGER', 'MSG', 'VIDEO', 'CAR', 'ISDN', 'MODEM', 'BBS', 'PCS', 'PREF']
```
