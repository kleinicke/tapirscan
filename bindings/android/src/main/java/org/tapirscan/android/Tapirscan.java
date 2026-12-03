package org.tapirscan.android;

import java.util.List;
import java.util.Optional;

/** Content parsing. Create a {@link Scanner} to scan images. */
public final class Tapirscan {
    private Tapirscan() {}

    /**
     * Structured content of decoded text, or empty for plain text. {@code gs1} parses the
     * text as a GS1 element string. See docs/CONTENT.md.
     */
    public static Optional<Content> parseContent(String text, boolean gs1) {
        return Content.parse(0, text, gs1);
    }

    /** Structured content of decoded text that is not a GS1 element string. */
    public static Optional<Content> parseContent(String text) {
        return Content.parse(0, text, false);
    }

    /**
     * Structured content of a decoded barcode, using its format, text and GS1 flag. The
     * format settles text that is ambiguous alone, such as an ITF-14 GTIN or a Leitcode.
     */
    public static Optional<Content> parseContent(Barcode barcode) {
        return Content.parse(barcode.format().bit(), barcode.text(), barcode.gs1().orElse(false));
    }

    static Optional<Barcode> highestSupport(List<Barcode> barcodes) {
        Barcode winner = null;
        for (Barcode barcode : barcodes) {
            if (winner == null || barcode.support() > winner.support()) winner = barcode;
        }
        return Optional.ofNullable(winner);
    }
}
