package org.tapirscan.android;

import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.EnumSet;
import java.util.HashSet;
import java.util.Optional;
import java.util.Set;

/** Runs the JNI bridge on a desktop JVM: java -Djava.library.path=... JniTest */
public final class JniTest {
    private static final String TEXT = "4006381333931";
    private static final String[] L = {"0001101", "0011001", "0010011", "0111101", "0100011",
        "0110001", "0101111", "0111011", "0110111", "0001011"};
    private static final String[] PARITY = {"LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG",
        "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"};
    static final int MODULE = 3, QUIET = 36, HEIGHT = 120;

    private static String invert(String bits) {
        StringBuilder out = new StringBuilder();
        for (char c : bits.toCharArray()) out.append(c == '0' ? '1' : '0');
        return out.toString();
    }

    static byte[] ean13(int[] size) {
        StringBuilder bits = new StringBuilder("101");
        int first = TEXT.charAt(0) - '0';
        for (int i = 1; i <= 6; i++) {
            String left = L[TEXT.charAt(i) - '0'];
            bits.append(PARITY[first].charAt(i - 1) == 'L' ? left
                    : new StringBuilder(invert(left)).reverse().toString());
        }
        bits.append("01010");
        for (int i = 7; i <= 12; i++) bits.append(invert(L[TEXT.charAt(i) - '0']));
        bits.append("101");
        int width = bits.length() * MODULE + 2 * QUIET;
        byte[] pixels = new byte[width * HEIGHT];
        Arrays.fill(pixels, (byte) 255);
        for (int i = 0; i < bits.length(); i++) {
            if (bits.charAt(i) != '1') continue;
            for (int y = 10; y < HEIGHT - 10; y++) {
                for (int x = 0; x < MODULE; x++) pixels[y * width + QUIET + i * MODULE + x] = 0;
            }
        }
        size[0] = width;
        return pixels;
    }

    /** Codabar characters as bar/space/bar/space/bar/space/bar; 1 marks a wide element. */
    private static final String CODABAR_CHARS = "0123456789-$:/.+ABCD";
    private static final String[] CODABAR = {"0000011", "0000110", "0001001", "1100000", "0010010",
        "1000010", "0100001", "0100100", "0110000", "1001000", "0001100", "0011000", "1000101",
        "1010001", "1010100", "0010101", "0011010", "0101001", "0001011", "0001110"};
    /** Start, data and stop as CODABAR_SYMBOLS in scripts/fixture_data.py. */
    static final String[][] CODABAR_SYMBOLS = {{"A", "123456", "B"}, {"C", "40156", "D"}, {"D", "7-$:/.+9", "A"}};
    static final int CODABAR_WIDTH = 480, CODABAR_BAND = 120;

    /** Codabar symbols stacked in bands, drawn as scripts/fixture_data.py draws them. */
    static byte[] codabar() {
        byte[] pixels = new byte[CODABAR_WIDTH * CODABAR_BAND * CODABAR_SYMBOLS.length];
        Arrays.fill(pixels, (byte) 255);
        for (int row = 0; row < CODABAR_SYMBOLS.length; row++) {
            String[] symbol = CODABAR_SYMBOLS[row];
            int x = 40;
            for (char c : (symbol[0] + symbol[1] + symbol[2]).toCharArray()) {
                String pattern = CODABAR[CODABAR_CHARS.indexOf(c)] + "0";
                // Narrow elements are 2 px, wide 5 px; a narrow gap separates characters.
                for (int i = 0; i < pattern.length(); i++) {
                    int size = pattern.charAt(i) == '1' ? 5 : 2;
                    if (i % 2 == 0 && i < pattern.length() - 1) {
                        for (int y = row * CODABAR_BAND + 20; y < row * CODABAR_BAND + 100; y++) {
                            Arrays.fill(pixels, y * CODABAR_WIDTH + x, y * CODABAR_WIDTH + x + size, (byte) 0);
                        }
                    }
                    x += size;
                }
            }
        }
        return pixels;
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private static Set<Format> only(Format... formats) {
        return EnumSet.copyOf(Arrays.asList(formats));
    }

    public static void main(String[] args) {
        SessionTest.main(args);
        int[] size = new int[1];
        byte[] pixels = ean13(size);
        int width = size[0];
        byte[] pair = new byte[3 * pixels.length];
        java.util.Arrays.fill(pair, (byte) 255);
        System.arraycopy(pixels, 0, pair, 0, pixels.length);
        System.arraycopy(pixels, 0, pair, 2 * pixels.length, pixels.length);
        try (Scanner scanner = new Scanner(ScannerOptions.defaults().withFormats(only(Format.EAN13)))) {
            ScanOptions first = ScanOptions.defaults().withStopAfterFirst(true);
            check(scanner.scan(pair, width, 3 * HEIGHT, 1, 0, first).barcodes().size() == 1, "first on array");
            ByteBuffer direct = ByteBuffer.allocateDirect(pair.length);
            direct.put(pair).flip();
            check(scanner.scan(direct, width, 3 * HEIGHT, 1, 0, first).barcodes().size() == 1, "first on direct buffer");
            check(scanner.scan(pair, width, 3 * HEIGHT, 1, 0).barcodes().size() == 2, "default remains multiple");
        }
        ScannerOptions low = ScannerOptions.defaults().withMode(Mode.LOW)
                .withFormats(only(Format.EAN13, Format.QR_CODE));
        try (Scanner scanner = new Scanner(low)) {
            check(scanner.options().equals(low), "options");
            ScanResult fromArray = scanner.scan(pixels, width, HEIGHT, 1, 0);
            check(fromArray.values().equals(Collections.singletonList(TEXT)), "array scan " + fromArray);
            Barcode barcode = fromArray.best().get();
            check(barcode.text().equals(TEXT) && barcode.format() == Format.EAN13, "format");
            check("EAN13".equals(barcode.format().toString()), "format name");
            check(barcode.polygon().size() == 4, "polygon");
            Rect rect = barcode.rect();
            check(rect.left() >= 0 && rect.width() > 0 && rect.height() > 0
                    && rect.left() + rect.width() <= width && rect.top() + rect.height() <= HEIGHT, "rect " + rect);
            check(!barcode.eanAddOn().isPresent() && !barcode.structuredAppend().isPresent()
                    && !barcode.composite().isPresent(), "optional fields");
            check(!Tapirscan.parseContent(barcode).isPresent(), "retail text has no content");
            // A direct buffer with padded rows, as camera planes have, is read in place.
            int stride = width + 16;
            ByteBuffer direct = ByteBuffer.allocateDirect(stride * HEIGHT + 5);
            direct.position(5);
            for (int y = 0; y < HEIGHT; y++) {
                direct.position(5 + y * stride);
                direct.put(pixels, y * width, width);
            }
            direct.position(5);
            ScanResult fromDirect = scanner.scan(direct, width, HEIGHT, 1, stride);
            check(fromDirect.equals(fromArray), "direct scan " + fromDirect);
            check(scanner.scan(new byte[width * HEIGHT], width, HEIGHT, 1, 0).barcodes().isEmpty(), "blank");
            check(!scanner.scan(new byte[width * HEIGHT], width, HEIGHT, 1, 0).best().isPresent(), "blank best");

            InspectionResult inspection = scanner.inspect(pixels, width, HEIGHT, 1, 0);
            check(inspection.barcodes().equals(fromArray.barcodes()), "inspect barcodes");
            check(inspection.width() == width && inspection.height() == HEIGHT, "inspect size");
            check(inspection.mode() == Mode.LOW && inspection.elapsedMs() >= 0, "inspect mode");
            check(inspection.diagnostics().startsWith("{"), "diagnostics");
            check(inspection.values().equals(fromArray.values()), "inspect values");
            check(scanner.inspect(direct, width, HEIGHT, 1, stride).barcodes().equals(fromArray.barcodes()),
                    "direct inspect");
            // tapirscan_parallel: 0 is the default, so zeroed native options keep it.
            check(Scanner.parallelCode(null) == 0 && Scanner.parallelCode(false) == 1
                    && Scanner.parallelCode(true) == 2, "parallel codes");
            for (boolean parallel : new boolean[] {false, true}) {
                try (Scanner threads = new Scanner(low.withParallel(parallel))) {
                    check(threads.scan(pixels, width, HEIGHT, 1, 0).equals(fromArray), "parallel " + parallel);
                }
            }

            try {
                scanner.scan(new byte[2], 3, 3, 1, 0);
                throw new AssertionError("short buffer accepted");
            } catch (ScannerException expected) {
                check(!expected.getMessage().isEmpty() && expected.code == 1, "message");
                check("invalid_input".equals(expected.codeName()), "code name");
            }
            try {
                scanner.scan(new byte[2], -3, 3, 1, 0);
                throw new AssertionError("negative width accepted");
            } catch (ScannerException expected) {
                check(expected.code == 1, "negative width code");
            }
        }
        // A per-call selection overrides the scanner's formats for that call only.
        try (Scanner qr = new Scanner(ScannerOptions.defaults().withFormats(only(Format.QR_CODE)))) {
            check(qr.scan(pixels, width, HEIGHT, 1, 0).barcodes().isEmpty(), "qr scanner ignores EAN-13");
            ScanOptions ean = ScanOptions.defaults().withFormats(only(Format.EAN13));
            check(qr.scan(pixels, width, HEIGHT, 1, 0, ean).values().equals(Collections.singletonList(TEXT)),
                    "override");
            check(qr.scan(pixels, width, HEIGHT, 1, 0).barcodes().isEmpty(), "override is per call");
            try {
                new ScanOptions(Optional.of(Collections.<Format>emptySet()));
                throw new AssertionError("empty override accepted");
            } catch (IllegalArgumentException expected) {
                // formats must be nonempty
            }
        }
        try (Scanner reader = new Scanner(ScannerOptions.defaults().withFormats(only(Format.CODABAR)))) {
            Set<String> expected = new HashSet<>();
            for (String[] symbol : CODABAR_SYMBOLS) expected.add(symbol[1] + " " + symbol[0] + symbol[2]);
            Set<String> read = new HashSet<>();
            ScanResult result = reader.scan(codabar(), CODABAR_WIDTH, CODABAR_BAND * CODABAR_SYMBOLS.length, 1, 0);
            for (Barcode b : result.barcodes()) {
                read.add(b.text() + " " + b.codabarStartStop().orElse("none"));
                check(b.symbologyIdentifier().equals(Optional.of("]F0")), "Codabar identifier");
            }
            check(read.equals(expected), "codabar start/stop " + read);
            check(!reader.scan(pixels, width, HEIGHT, 1, 0, ScanOptions.defaults().withFormats(only(Format.EAN13)))
                    .best().get().codabarStartStop().isPresent(), "no start/stop outside Codabar");
        }
        // RM4SCC (bit 32) "W1J0TR01" with its check character: Ascender, Descender, Full or Tracker bars.
        String bars = "AAFDTTDAFADTFTTFFFDATFTADTTFFTDAFAFDTF";
        int postalWidth = 12 * bars.length() + 40;
        byte[] postal = new byte[postalWidth * 64];
        Arrays.fill(postal, (byte) 255);
        for (int i = 0; i < bars.length(); i++) {
            char bar = bars.charAt(i);
            int top = bar == 'A' || bar == 'F' ? 12 : 26, bottom = bar == 'D' || bar == 'F' ? 52 : 38;
            for (int y = top; y < bottom; y++)
                Arrays.fill(postal, y * postalWidth + 20 + 12 * i, y * postalWidth + 26 + 12 * i, (byte) 0);
        }
        check(Format.RM4SCC.bit() == 1L << 32 && !Format.ALL.contains(Format.RM4SCC), "RM4SCC bit");
        try (Scanner common = new Scanner()) {
            check(common.scan(postal, postalWidth, 64, 1, 0).barcodes().isEmpty(), "RM4SCC is opt-in");
            Barcode postalRead = common.scan(postal, postalWidth, 64, 1, 0,
                    ScanOptions.defaults().withFormats(only(Format.RM4SCC))).best().get();
            check(postalRead.format() == Format.RM4SCC && postalRead.text().equals("W1J0TR01"), "RM4SCC read");
            check(!postalRead.symbologyIdentifier().isPresent(), "no identifier for RM4SCC");
        }
        Scanner closed = new Scanner();
        closed.close();
        closed.close();
        try {
            closed.scan(pixels, width, HEIGHT, 1, 0);
            throw new AssertionError("closed scanner accepted a scan");
        } catch (IllegalStateException expected) {
            // use after close
        }
        try {
            new ScannerOptions(Mode.MEDIUM, Collections.<Format>emptySet(), EanAddOnPolicy.IGNORE);
            throw new AssertionError("empty formats accepted");
        } catch (IllegalArgumentException expected) {
            // formats must be nonempty
        }
        // Presets and opt-in formats.
        check(Format.LINEAR.contains(Format.CODE93) && !Format.LINEAR.contains(Format.QR_CODE), "linear preset");
        check(Format.MATRIX.contains(Format.AZTEC) && !Format.MATRIX.contains(Format.EAN13), "matrix preset");
        check(!Format.ALL.contains(Format.PZN) && Format.ALL.contains(Format.MAXI_CODE), "all preset");
        check(!Format.ALL.contains(Format.GS1_COMPOSITE) && Format.GS1.contains(Format.GS1_COMPOSITE), "gs1 preset");
        new Scanner(new ScannerOptions(Mode.LOW, only(Format.CODE32, Format.PZN, Format.MSI_PLESSEY,
                Format.INDUSTRIAL25, Format.PHARMACODE),
                EanAddOnPolicy.READ)).close();
        Content wifi = Tapirscan.parseContent("WIFI:S:Café;T:WPA;P:secret;;").get();
        check(wifi.kind() == ContentKind.WIFI && "WiFi".equals(wifi.kind().toString()), "wifi kind");
        check("Café".equals(wifi.get("ssid").get()) && !wifi.get("hidden").isPresent()
                && wifi.fields().size() == 3, "wifi fields");
        check(Tapirscan.parseContent("0109506000134352", true).get().getAll("01")
                .equals(Collections.singletonList("09506000134352")), "gs1");
        check(!Tapirscan.parseContent("0109506000134352").isPresent(), "plain digits");
        byte[] digits = "21348075012255".getBytes(StandardCharsets.UTF_8);
        Rect border = new Barcode(digits, Format.ITF.bit(), new double[] {-3.5, -2, 6.5, -2, 6.5, 4, -3.5, 4}, 1,
                null, null, -1, -1, 0, 0, null, -1, null, 0, -1, null).rect();
        check(border.equals(new Rect(0, 0, 7, 4)), "rect at the border " + border);
        Barcode leitcode = new Barcode(digits, Format.ITF.bit(), new double[8], 1, null, null, -1, -1,
                0, 0, null, -1, null, 0, -1, null);
        // The constructor JNI calls: composite parts appear only with a linear format.
        Barcode parts = new Barcode(digits, Format.GS1_COMPOSITE.bit(), new double[8], 1, null, null, -1, -1,
                0, 0, null, -1, null, Format.EAN13.bit(), 3, null);
        check(!leitcode.composite().isPresent() && parts.composite().get().linearFormat() == Format.EAN13
                && parts.composite().get().linearLength() == 3, "composite");
        check(!Tapirscan.parseContent(leitcode.text()).isPresent(), "leitcode text alone");
        Content post = Tapirscan.parseContent(leitcode).get();
        check(post.kind() == ContentKind.LEITCODE && "21348".equals(post.get("postalCode").get()), "leitcode");
        System.out.println("android JNI bridge: OK");
    }
}
