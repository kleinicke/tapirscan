package org.tapirscan;

import java.util.List;
import java.util.Optional;

/** Value semantics, the named C layouts and a drawn postal symbol, without image fixtures. */
public final class ApiTest {
    private static void check(boolean value) {
        if (!value) throw new AssertionError("API contract failed");
    }

    private static Barcode barcode(byte[] bytes, long support) {
        return new Barcode("value", Format.QR_CODE,
                List.of(new Point(1, 2), new Point(3, 2), new Point(3, 4), new Point(1, 4)),
                support, Optional.of(bytes), Optional.empty(), false, false, Optional.empty(), Optional.empty(), Optional.empty(), Optional.empty());
    }

    public static void main(String[] args) throws InterruptedException {
        byte[] bytes = {0, 1, -1};
        Barcode a = barcode(bytes, 5), b = barcode(bytes.clone(), 5);
        check(a.equals(b) && a.hashCode() == b.hashCode());
        bytes[0] = 99;
        a.payloadBytes().orElseThrow()[0] = 88;
        check(a.equals(b));
        check(!a.equals(barcode(new byte[]{1}, 5)));
        Barcode border = new Barcode("value", Format.QR_CODE,
                List.of(new Point(-3.5, -2), new Point(6.5, -2), new Point(6.5, 4), new Point(-3.5, 4)),
                1, Optional.empty(), Optional.empty(), false, false, Optional.empty(), Optional.empty(), Optional.empty(), Optional.empty());
        check(border.rect().equals(new Rect(0, 0, 7, 4)));
        var source = new java.util.ArrayList<>(List.of(a, b));
        var compact = new ScanResult(source);
        source.clear();
        check(compact.values().equals(List.of("value", "value")));
        check(compact.best().orElseThrow() == a);
        check(new ScanResult(List.of()).best().isEmpty());
        InspectionResult result = new InspectionResult(List.of(a, b), List.of(), 3, 3, Mode.MEDIUM, 0, "{}");
        check(result.best().orElseThrow() == a);
        Barcode stronger = barcode(new byte[]{2}, 6);
        check(new ScanResult(List.of(a, stronger, b)).best().orElseThrow() == stronger);
        check(new ScanResult(List.of()).best().isEmpty());
        check(Native.IMAGE.byteSize() == 48 && Native.SUMMARY.byteSize() == 48);
        check(Native.BARCODE.byteSize() == 160 && Native.REGION.byteSize() == 80);
        check(Native.SCANNER_OPTIONS.byteSize() == 24 && Native.SCAN_OPTIONS.byteSize() == 24);
        check(Native.offset(Native.SCAN_OPTIONS, "stopAfterFirst") == 16);
        check(ScanOptions.defaults().withStopAfterFirst(true).withFormats(java.util.Set.of(Format.EAN13)).stopAfterFirst());
        check(ScannerOptions.defaults().parallel() && !ScannerOptions.defaults().withParallel(false).parallel());
        check(Native.offset(Native.IMAGE, "channels") == 4 && Native.offset(Native.IMAGE, "stride") == 32);
        check(Native.offset(Native.IMAGE, "data") == 40);
        check(Native.offset(Native.SCANNER_OPTIONS, "formats") == 8 && Native.offset(Native.SCAN_OPTIONS, "formats") == 8);
        check(Native.offset(Native.REGION, "polygon") == 8 && Native.offset(Native.REGION, "format") == 72);
        check(Native.CONTENT_SUMMARY.byteSize() == 16 && Native.CONTENT_LENGTHS.byteSize() == 24);
        check(Native.offset(Native.CONTENT_SUMMARY, "fieldCount") == 8);
        check(Native.offset(Native.CONTENT_LENGTHS, "nameLength") == 8);
        Content wifi = Tapirscan.parseContent("WIFI:S:Café;T:WPA;P:secret;;").orElseThrow();
        check(wifi.kind() == ContentKind.WIFI && wifi.kind().toString().equals("WiFi"));
        check(wifi.get("ssid").equals(Optional.of("Café")) && wifi.get("hidden").isEmpty());
        check(wifi.fields().size() == 3 && wifi.getAll("password").equals(List.of("secret")));
        Barcode gs1 = new Barcode("0109506000134352", Format.CODE128, a.polygon(), 1, Optional.empty(),
                Optional.empty(), true, false, Optional.empty(), Optional.empty(), Optional.empty(), Optional.empty());
        check(Tapirscan.parseContent(gs1).orElseThrow().get("01").equals(Optional.of("09506000134352")));
        check(Tapirscan.parseContent(gs1.text(), false).isEmpty());
        Barcode leitcode = new Barcode("21348075012255", Format.ITF, a.polygon(), 1, Optional.empty(),
                Optional.empty(), false, false, Optional.empty(), Optional.empty(), Optional.empty(), Optional.empty());
        check(Tapirscan.parseContent(leitcode.text()).isEmpty());
        Content post = Tapirscan.parseContent(leitcode).orElseThrow();
        check(post.kind() == ContentKind.LEITCODE && post.get("postalCode").equals(Optional.of("21348")));
        check(Tapirscan.parseContent("").isEmpty());
        check(Native.offset(Native.SUMMARY, "mode") == 4 && Native.offset(Native.SUMMARY, "elapsedMs") == 40);
        for (Mode mode : Mode.values()) check(Mode.fromCode(mode.code()) == mode);
        for (Format format : Format.values()) check(Format.fromBit(format.bit()) == format);
        check(Format.RMQR_CODE.bit() == 1L << 31);
        check(Format.ALL.contains(Format.GS1_COMPOSITE) && !Format.EXTENDED.contains(Format.GS1_COMPOSITE));
        // Formats above bit 31 survive the mask, the native call and the result.
        check(Format.RM4SCC.bit() == 1L << 32 && Format.fromBit(1L << 32) == Format.RM4SCC);
        check(Format.mask(java.util.Set.of(Format.RM4SCC, Format.EAN13)) == (1L << 32 | Format.EAN13.bit()));
        check(EanAddOnPolicy.REQUIRE.code() == 2);
        // Only the addressed rows are copied, and never more than the native layout limit.
        check(Image.gray(new byte[100], 3, 3).withStride(10).addressedBytes() == 23);
        check(Image.gray(new byte[4], 3, 3).addressedBytes() == 4);
        try {
            Image.gray(new byte[9], -3, 3);
            throw new AssertionError("Negative width accepted");
        } catch (IllegalArgumentException expected) {
            // Native fields are unsigned.
        }
        check(Native.offset(Native.BARCODE, "polygon") == 8 && Native.offset(Native.BARCODE, "support") == 72);
        check(Native.offset(Native.BARCODE, "readerInitialization") == 88);
        check(Native.offset(Native.BARCODE, "appendIdLength") == 136);
        check(Native.offset(Native.BARCODE, "compositeLinearFormat") == 144);
        check(Native.offset(Native.BARCODE, "compositeLinearLength") == 152);
        // Composite parts take part in value equality.
        check(a.composite().isEmpty());
        Barcode parts = new Barcode(a.text(), a.format(), a.polygon(), a.support(), a.payloadBytes(),
                a.eanAddOn(), a.gs1(), a.readerInitialization(), a.structuredAppend(), a.codabarStartStop(),
                Optional.of(new Composite(Format.EAN13, 3)), Optional.empty());
        check(!a.equals(parts) && parts.composite().orElseThrow().linearLength() == 3);
        check(a.symbologyIdentifier().isEmpty());
        Barcode identified = new Barcode(a.text(), a.format(), a.polygon(), a.support(), a.payloadBytes(),
                a.eanAddOn(), a.gs1(), a.readerInitialization(), a.structuredAppend(), a.codabarStartStop(),
                a.composite(), Optional.of("]Q1"));
        check(!a.equals(identified) && identified.symbologyIdentifier().orElseThrow().equals("]Q1"));
        try (Scanner scanner = new Scanner()) {
            try {
                scanner.scan(Image.gray(new byte[1], 3, 3));
                throw new AssertionError("Short input accepted");
            } catch (ScannerException error) {
                check(error.code == 1 && error.getMessage().contains("buffer"));
            }
            // Zero-copy segments must be open and usable on the scanning thread.
            java.lang.foreign.MemorySegment closed;
            try (java.lang.foreign.Arena arena = java.lang.foreign.Arena.ofConfined()) {
                closed = arena.allocate(9);
            }
            try {
                scanner.scan(new Image(closed, 3, 3, 1, 3));
                throw new AssertionError("Closed segment accepted");
            } catch (IllegalStateException expected) {
                check(expected.getMessage().contains("closed"));
            }
            java.lang.foreign.MemorySegment[] foreign = new java.lang.foreign.MemorySegment[1];
            Thread owner = new Thread(() -> foreign[0] = java.lang.foreign.Arena.ofConfined().allocate(9));
            owner.start();
            owner.join();
            try {
                scanner.scan(new Image(foreign[0], 3, 3, 1, 3));
                throw new AssertionError("Foreign-thread segment accepted");
            } catch (IllegalStateException expected) {
                check(expected.getMessage().contains("thread"));
            }
            // Heap pixels share one reused native buffer: a larger image grows it, a smaller
            // one reuses it, and another thread may scan with the same scanner in turn.
            check(scanner.scan(Image.gray(new byte[64 * 48], 64, 48)).barcodes().isEmpty());
            check(scanner.scan(Image.gray(new byte[9], 3, 3)).barcodes().isEmpty());
            boolean[] scanned = new boolean[1];
            Thread other = new Thread(() ->
                    scanned[0] = scanner.scan(Image.gray(new byte[128 * 96], 128, 96)).barcodes().isEmpty());
            other.start();
            other.join();
            check(scanned[0]);
            check(scanner.scan(Image.gray(new byte[9], 3, 3)).barcodes().isEmpty());
            Image postal = rm4scc();
            check(scanner.scan(postal).barcodes().isEmpty());
            List<Barcode> read = scanner.scan(postal, ScanOptions.defaults().withFormats(java.util.Set.of(Format.RM4SCC)))
                    .barcodes();
            check(read.size() == 1 && read.get(0).format() == Format.RM4SCC && read.get(0).text().equals("W1J0TR01"));
            check(read.get(0).composite().isEmpty());
        }
    }

    /** RM4SCC "W1J0TR01" with its check character: ascender, descender, full or tracker bars. */
    private static Image rm4scc() {
        String bars = "AAFDTTDAFADTFTTFFFDATFTADTTFFTDAFAFDTF";
        int width = 12 * bars.length() + 40, height = 64;
        byte[] pixels = new byte[width * height];
        java.util.Arrays.fill(pixels, (byte) 255);
        for (int i = 0; i < bars.length(); i++) {
            char bar = bars.charAt(i);
            int top = bar == 'A' || bar == 'F' ? 12 : 26, bottom = bar == 'D' || bar == 'F' ? 52 : 38;
            for (int y = top; y < bottom; y++) java.util.Arrays.fill(pixels, y * width + 20 + 12 * i, y * width + 26 + 12 * i, (byte) 0);
        }
        return Image.gray(pixels, width, height);
    }
}
