# Tapirscan for Java

`scan(image)` returns `ScanResult` with decoded text, format
and source-image polygons. Use `result.values()` for strings and
`result.barcodes()` for located reads; both are empty when nothing was decoded.

```java
var result = Tapirscan.scan(Image.gray(pixels, width, height));
for (var barcode : result.barcodes()) System.out.println(barcode.text());
```

An image file is decoded with `ImageIO`; drawing it once gives packed gray pixels:

```java
var picture = javax.imageio.ImageIO.read(new java.io.File("label.jpg"));
int width = picture.getWidth(), height = picture.getHeight();
var gray = new java.awt.image.BufferedImage(width, height, java.awt.image.BufferedImage.TYPE_BYTE_GRAY);
gray.createGraphics().drawImage(picture, 0, 0, java.awt.Color.WHITE, null);
byte[] pixels = ((java.awt.image.DataBufferByte) gray.getRaster().getDataBuffer()).getData();
```

Reuse `Scanner.scan` across images. Call `inspect` for an `InspectionResult`
with unread regions, timing and diagnostics.

Defaults are Medium effort and common formats (EAN13, UPCA, EAN8, UPCE, Code128, Code39, ITF, QRCode and DataMatrix). The
dependency-free binding needs JDK 22 or newer, where the foreign function and
memory API (FFM) is final, and uses one native library that contains every
effort mode.

```java
import org.tapirscan.*;

byte[] pixels = new byte[640 * 480];
java.util.Arrays.fill(pixels, (byte) 255);
InspectionResult result = Tapirscan.inspect(Image.gray(pixels, 640, 480));
for (Barcode barcode : result.barcodes()) {
    System.out.println(barcode.text() + " " + barcode.format() + " " + barcode.polygon());
}
System.out.println(result.undecoded().size() + " undecoded");
```

If nothing is decoded, `barcodes()` is empty. Java-side validation can throw
`IllegalArgumentException`; scanning after close throws `IllegalStateException`.
Native validation and engine failures throw `ScannerException`, whose `code` is
the native status. Results are immutable records that outlive the scanner.
Support, undecoded regions and duplicate payloads are described in
[API design](https://github.com/kleinicke/tapirscan/blob/main/docs/API_DESIGN.md).

## Reuse and configuration

```java
ScannerOptions options = ScannerOptions.defaults()
        .withMode(Mode.HIGH)
        .withFormats(java.util.Set.of(Format.EAN13, Format.QR_CODE));
try (Scanner scanner = new Scanner(options)) {
    var result = scanner.scan(Image.rgba(pixels, width, height),
            ScanOptions.defaults().withFormats(java.util.Set.of(Format.QR_CODE)));
    result.best().ifPresent(best -> System.out.println(best.text()));
}
```

`new Scanner()` uses the defaults. Reuse a scanner across images and close it,
or use try-with-resources. Scans on one scanner serialize; separate scanners run
concurrently.
`Tapirscan.inspect(image, options)` uses a temporary scanner for one image.

| Scanner option   | Default                 | Choices                                 |
| ---------------- | ----------------------- | --------------------------------------- |
| `mode`           | `Mode.MEDIUM`           | `LOW`, `MEDIUM`, `HIGH`                 |
| `formats`        | `Format.COMMON`         | Any nonempty `Set<Format>`, or a preset |
| `eanAddOnPolicy` | `EanAddOnPolicy.IGNORE` | `IGNORE`, `READ`, `REQUIRE`             |
| `parallel`       | `true`                  | `true`, `false`                         |

`parallel` runs one scan's formats on separate threads where the host allows it;
results are identical either way. Use `withParallel(false)` when you already run one
scanner per core.

Presets: `Format.RETAIL`, `COMMON_1D`, `COMMON`, `LINEAR`, `MATRIX`, `GS1` and
`ALL`. `ALL` leaves out the opt-in formats, such as `DOT_CODE`, which are selected by
name. Set the supplement policy with `withEanAddOnPolicy`. See
[format and keyword-group matrix](https://github.com/kleinicke/tapirscan/blob/main/docs/FORMATS.md#format-matrix).
Add formats to a group with a set of your own:

```java
Set<Format> formats = EnumSet.of(Format.DOT_CODE);
formats.addAll(Format.GS1);
```

| Per-scan option  | Default            | Meaning                                                           |
| ---------------- | ------------------ | ----------------------------------------------------------------- |
| `formats`        | `Optional.empty()` | Readers for this call, replacing the scanner's formats            |
| `stopAfterFirst` | `false`            | Return at most one barcode and stop at the first that is accepted |

Per-call options never change the scanner's configuration.

## Results

`ScanResult` provides `barcodes()`, `values()` and `best()`. `best()` returns an
`Optional<Barcode>` holding the read with the largest `support` (first read wins
ties), empty when nothing was decoded.

`InspectionResult` has the same methods plus `undecoded()`, `width()`,
`height()`, `mode()`, `elapsedMs()` and `diagnostics()` (JSON text with an
unstable schema).

`Barcode` contains `text()`, `format()`, `polygon()` (four `Point`s in
source-image pixels, top-left origin), `support()`, the booleans `gs1()` and
`readerInitialization()`, and optional `payloadBytes()`, `eanAddOn()`,
`structuredAppend()`, `codabarStartStop()` (Codabar start and stop
characters such as `"AB"`, which `text()` omits), `composite()` and
`symbologyIdentifier()` (the
[ISO/IEC 15424 identifier](../../docs/FORMATS.md#symbology-identifiers) such as
`"]C1"`). An empty
optional means the reader did not report it. A GS1 Composite read has a
`Composite(Format linearFormat, long linearLength)`: its text starts with the
linear symbol's element string, `linearLength` characters long, and the 2D
component's element string follows.
`rect()` returns `Rect(int left, int top, int width, int height)`. `Format.toString()`
gives names such as `"QRCode"`.

## Structured content

`Tapirscan.parseContent(barcode)` returns the named fields of GS1, Wi-Fi,
contact, payment and similar payloads; `parseContent(text)` and
`parseContent(text, gs1)` parse any text.

```java
Tapirscan.parseContent(barcode)
        .filter(content -> content.kind() == ContentKind.GS1)
        .flatMap(content -> content.get("01"))
        .ifPresent(gtin -> System.out.println("GTIN " + gtin));
```

Kinds and fields: [structured content](../../docs/CONTENT.md).

## Images

`Image.gray`, `Image.rgb` and `Image.rgba` take a byte array or a
`MemorySegment`, width and height; `.withStride(bytesPerRow)` describes padded
rows. Size limits and conversion rules are in
[API design](https://github.com/kleinicke/tapirscan/blob/main/docs/API_DESIGN.md#images).

Byte arrays are copied when scanning, limited to the addressed bytes, into a buffer the
scanner reuses until `close()`. Native segments are read in place without a copy, which
suits camera frames: wrap a direct `ByteBuffer` with `MemorySegment.ofBuffer(buffer)`.
Keep a native segment alive and unchanged until the scan returns. Pass the pixels
as you have them: gray rows are scanned in place, and RGB and RGBA are turned to gray
once per scan.

## Fast scanning

For a single item, pass `ScanOptions.defaults().withStopAfterFirst(true)` to `scan` or `inspect`. Each call can return zero or one barcode.

Create one `Scanner` per thread and reuse it; `Tapirscan.scan` creates a scanner
per call. Select only the formats you need, since each enabled 2D format searches
the whole image. Medium suits camera frames too: `Mode.LOW` is faster per frame
but reads fewer blurred and small codes. Scans with several
formats also use extra threads internally; on servers that already run one scanner
per core, use `withParallel(false)`. Kotlin on the JVM uses the same API. See
[fast end-to-end scanning](https://github.com/kleinicke/tapirscan/blob/main/docs/PERFORMANCE.md).

## Building and loading the native library

The native library comes prebuilt for Linux, macOS and Windows in the
`tapirscan-VERSION-PLATFORM.zip` archives of each [GitHub release](https://github.com/kleinicke/tapirscan/releases),
under `lib/` (see the
[C binding](https://github.com/kleinicke/tapirscan/blob/main/bindings/c/README.md#prebuilt-libraries)
for the platforms). Copy that library to `build/native/` instead of running
`build_native.py`; `build_java.py` then needs only a JDK to build and test the
JAR, and applications load the library as described below.

```sh
python3 scripts/build_native.py
python3 scripts/build_java.py
java --enable-native-access=ALL-UNNAMED -Dtapirscan.library=build/native/libtapirscan.dylib \
    -cp build/java/tapirscan-1.8.1.jar:. MyApp
```

The library is located through the `tapirscan.library` system property (a
file) or the operating system's library search path. If the library cannot be
found, creating the first scanner throws `IllegalArgumentException` from the
JDK's library lookup; an incompatible build throws `IllegalStateException`
("Native ABI mismatch" or a missing symbol). Rebuild the library to match.
`--enable-native-access=ALL-UNNAMED` avoids the JDK's native-access warning. The
JAR and the native library are distributed separately. This binding needs the
Foreign Function & Memory API, which Android lacks; Android apps use the
[Android AAR](../android/README.md), a JNI bridge with its own small API.

## License

Tapirscan is dual-licensed under **MIT OR Apache-2.0**, at your option.
See the [full license texts](https://tapirscan.dev/license/).
Third-party components retain their own licenses and notices.
