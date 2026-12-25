package org.tapirscan;

import java.util.Arrays;
import java.util.Objects;
import java.util.List;
import java.util.Optional;

/**
 * A decoded physical instance. Equal values at distinct locations remain separate.
 *
 * @param support uncalibrated, reader-specific evidence used by {@code best()}
 * @param payloadBytes original decoded bytes where the reader reports them
 * @param gs1 whether the symbol marks its data as GS1
 * @param readerInitialization whether the symbol is meant to program a reader
 * @param codabarStartStop Codabar start and stop characters (A to D) in reading order,
 *     such as {@code "AB"}, which {@code text} omits; empty for other formats
 * @param composite the parts of a GS1 Composite read; empty for other reads
 * @param symbologyIdentifier the ISO/IEC 15424 identifier such as {@code "]C1"}, which tells a
 *     receiver of {@code text} its symbology and whether it is GS1 data; empty for formats
 *     without a code of their own; {@code "]E0"} needs 13 digits, also for UPC-A and UPC-E,
 *     see {@code docs/FORMATS.md}
 */
public record Barcode(
        String text,
        Format format,
        List<Point> polygon,
        long support,
        Optional<byte[]> payloadBytes,
        Optional<String> eanAddOn,
        boolean gs1,
        boolean readerInitialization,
        Optional<StructuredAppend> structuredAppend,
        Optional<String> codabarStartStop,
        Optional<Composite> composite,
        Optional<String> symbologyIdentifier) {
    public Barcode {
        polygon = List.copyOf(polygon);
        payloadBytes = payloadBytes.map(byte[]::clone);
    }

    @Override
    public Optional<byte[]> payloadBytes() {
        return payloadBytes.map(byte[]::clone);
    }

    @Override
    public boolean equals(Object other) {
        if (this == other) return true;
        if (!(other instanceof Barcode b)) return false;
        return support == b.support && Objects.equals(text, b.text) && format == b.format
                && polygon.equals(b.polygon)
                && Arrays.equals(payloadBytes.orElse(null), b.payloadBytes.orElse(null))
                && eanAddOn.equals(b.eanAddOn) && gs1 == b.gs1
                && readerInitialization == b.readerInitialization
                && structuredAppend.equals(b.structuredAppend)
                && codabarStartStop.equals(b.codabarStartStop)
                && composite.equals(b.composite)
                && symbologyIdentifier.equals(b.symbologyIdentifier);
    }

    @Override
    public int hashCode() {
        return Objects.hash(text, format, polygon, support,
                Arrays.hashCode(payloadBytes.orElse(null)), eanAddOn, gs1,
                readerInitialization, structuredAppend, codabarStartStop, composite,
                symbologyIdentifier);
    }

    /** Enclosing integer pixel bounds, from floor(minimum) to ceil(maximum), never starting below 0. */
    public Rect rect() {
        double left = Double.POSITIVE_INFINITY, top = Double.POSITIVE_INFINITY;
        double right = Double.NEGATIVE_INFINITY, bottom = Double.NEGATIVE_INFINITY;
        for (Point p : polygon) {
            left = Math.min(left, p.x());
            top = Math.min(top, p.y());
            right = Math.max(right, p.x());
            bottom = Math.max(bottom, p.y());
        }
        left = Math.max(Math.floor(left), 0);
        top = Math.max(Math.floor(top), 0);
        right = Math.max(Math.ceil(right), 0);
        bottom = Math.max(Math.ceil(bottom), 0);
        // Casting from double saturates; subtracting in double avoids int overflow.
        return new Rect((int) left, (int) top, (int) (right - left), (int) (bottom - top));
    }
}
