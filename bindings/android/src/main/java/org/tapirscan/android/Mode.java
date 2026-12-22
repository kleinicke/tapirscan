package org.tapirscan.android;

/** Work effort. {@link #MEDIUM} is the default. */
public enum Mode {
    /** Least work, intended for clear images and inexpensive retries. */
    LOW(0, "low"),
    /** Default balance of work and recovery. */
    MEDIUM(1, "medium"),
    /**
     * Everything {@link #MEDIUM} does, then again on altered copies of the image: a few more codes
     * in difficult images for two to three times the time.
     */
    HIGH(2, "high");

    /** The former fourth mode, now the same as {@link #HIGH}. */
    public static final Mode VERY_HIGH = HIGH;

    private final int code;
    private final String schemaName;

    Mode(int code, String schemaName) {
        this.code = code;
        this.schemaName = schemaName;
    }

    /** Native {@code TAPIRSCAN_MODE_*} value. */
    int code() {
        return code;
    }

    static Mode fromCode(int code) {
        for (Mode mode : values()) if (mode.code == code) return mode;
        throw new IllegalStateException("Unknown native mode " + code);
    }

    /** Stable name shared with the other language bindings, such as {@code "medium"}. */
    @Override
    public String toString() {
        return schemaName;
    }
}
