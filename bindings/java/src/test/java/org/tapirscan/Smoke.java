package org.tapirscan;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/** Scan a raw pixel file and print the typed result as JSON, like the C++ example. */
public final class Smoke {
    private static String quoted(String text) {
        StringBuilder out = new StringBuilder("\"");
        for (char c : text.toCharArray()) {
            if (c == '"' || c == '\\') out.append('\\').append(c);
            else if (c < 32) out.append(String.format(Locale.ROOT, "\\u%04x", (int) c));
            else out.append(c);
        }
        return out.append('"').toString();
    }

    private static String content(Barcode barcode) {
        return Tapirscan.parseContent(barcode).map(content -> {
            StringBuilder out = new StringBuilder("{\"kind\":").append(quoted(content.kind().toString()))
                    .append(",\"fields\":[");
            for (ContentField f : content.fields()) {
                if (out.charAt(out.length() - 1) != '[') out.append(',');
                out.append("{\"name\":").append(quoted(f.name())).append(",\"value\":").append(quoted(f.value())).append('}');
            }
            return out.append("]}").toString();
        }).orElse("null");
    }

    private static String polygon(List<Point> points) {
        StringBuilder out = new StringBuilder("[");
        for (Point p : points) {
            if (out.length() > 1) out.append(',');
            out.append('[').append(p.x()).append(',').append(p.y()).append(']');
        }
        return out.append(']').toString();
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 6 && args.length != 8) {
            throw new IllegalArgumentException("mode width height channels stride pixels [debug formats]");
        }
        Mode mode = Mode.valueOf(args[0].replace('-', '_').toUpperCase(Locale.ROOT));
        byte[] pixels = Files.readAllBytes(Path.of(args[5]));
        Image image = new Image(MemorySegment.ofArray(pixels), Integer.parseInt(args[1]),
                Integer.parseInt(args[2]), Integer.parseInt(args[3]), Integer.parseInt(args[4]));
        ScanOptions options = ScanOptions.defaults();
        if (args.length == 8) {
            long mask = Long.parseUnsignedLong(args[7]);
            Set<Format> formats = Set.copyOf(java.util.Arrays.stream(Format.values()).filter(f -> (mask & f.bit()) != 0).toList());
            options = options.withFormats(formats);
        }
        Scanner scanner = new Scanner(ScannerOptions.defaults().withMode(mode));
        InspectionResult result;
        try (scanner) {
            result = scanner.inspect(image, options);
            ScanResult compact = scanner.scan(image, options);
            List<Barcode> barcodes = compact.barcodes();
            if (compact.barcodes().size() > 1) {
                ScanOptions first = options.withStopAfterFirst(true);
                if (scanner.scan(image, first).barcodes().size() != 1) throw new AssertionError("Expected one barcode");
                if (!scanner.scan(image, options).equals(compact)) throw new AssertionError("First-hit option persisted");
            }
            if (!compact.values().equals(result.values())) throw new AssertionError("Values differ");
            if (!barcodes.equals(result.barcodes())) throw new AssertionError("Scan/inspect differ");
            if (!compact.best().equals(result.best())) throw new AssertionError("best differs");
            try (Arena arena = Arena.ofConfined()) {
                // Native segments are scanned in place and must match the copied heap path.
                MemorySegment direct = arena.allocate(pixels.length).copyFrom(image.pixels());
                Image nativeImage = new Image(direct, image.width(), image.height(), image.channels(), image.stride());
                if (!scanner.scan(nativeImage, options).equals(compact)) throw new AssertionError("Native input differs");
            }
            for (boolean parallel : new boolean[] {true, false}) {
                try (Scanner configured = new Scanner(ScannerOptions.defaults().withMode(mode).withParallel(parallel))) {
                    if (!configured.scan(image, options).equals(compact)) throw new AssertionError("parallel=" + parallel + " differs");
                }
            }
            try {
                scanner.scan(Image.gray(new byte[1], image.width(), image.height()));
                throw new AssertionError("Short input accepted");
            } catch (ScannerException expected) {
                if (expected.code != 1) throw expected;
            }
        }
        scanner.close();
        try {
            scanner.scan(image);
            throw new AssertionError("Closed scanner accepted");
        } catch (IllegalStateException expected) {
            // Results own their data and remain usable after closing.
        }
        if (result.mode() != mode) throw new AssertionError("Mode was not applied");

        StringBuilder out = new StringBuilder();
        out.append("{\"mode\":").append(quoted(result.mode().toString()))
                .append(",\"best\":").append(result.best().isPresent() ? result.barcodes().indexOf(result.best().orElseThrow()) : "null")
                .append(",\"barcodes\":[");
        for (int i = 0; i < result.barcodes().size(); i++) {
            Barcode b = result.barcodes().get(i);
            out.append(i == 0 ? "" : ",").append("{\"text\":").append(quoted(b.text()))
                    .append(",\"format\":").append(quoted(b.format().toString()))
                    .append(",\"support\":").append(b.support())
                    .append(",\"polygon\":").append(polygon(b.polygon()))
                    .append(",\"content\":").append(content(b))
                    .append(",\"codabarStartStop\":").append(b.codabarStartStop().map(Smoke::quoted).orElse("null"))
                    .append(",\"symbologyIdentifier\":").append(b.symbologyIdentifier().map(Smoke::quoted).orElse("null"))
                    .append('}');
        }
        out.append("],\"undecoded\":[");
        for (int i = 0; i < result.undecoded().size(); i++) {
            UndecodedRegion r = result.undecoded().get(i);
            out.append(i == 0 ? "" : ",").append("{\"format\":")
                    .append(quoted(r.format().map(Format::toString).orElse("Unknown")))
                    .append(",\"polygon\":").append(polygon(r.polygon())).append('}');
        }
        out.append("],\"debug\":").append((args.length == 8 && args[6].equals("1") ? result.diagnostics() : "null")).append('}');
        System.out.println(out);
    }
}
