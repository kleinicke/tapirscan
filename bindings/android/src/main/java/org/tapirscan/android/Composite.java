package org.tapirscan.android;

import java.util.Objects;

/**
 * The parts of a GS1 Composite read. The text starts with the linear symbol's element
 * string, {@link #linearLength()} characters long; the 2D component's element string follows.
 */
public final class Composite {
    private final Format linearFormat;
    private final long linearLength;

    Composite(Format linearFormat, long linearLength) {
        this.linearFormat = linearFormat;
        this.linearLength = linearLength;
    }

    public Format linearFormat() {
        return linearFormat;
    }

    public long linearLength() {
        return linearLength;
    }

    @Override
    public boolean equals(Object other) {
        if (!(other instanceof Composite)) return false;
        Composite c = (Composite) other;
        return linearFormat == c.linearFormat && linearLength == c.linearLength;
    }

    @Override
    public int hashCode() {
        return Objects.hash(linearFormat, linearLength);
    }

    @Override
    public String toString() {
        return "Composite[linearFormat=" + linearFormat + ", linearLength=" + linearLength + "]";
    }
}
