package org.tapirscan;

import static java.lang.foreign.ValueLayout.JAVA_BYTE;
import static java.lang.foreign.ValueLayout.JAVA_INT;
import static java.lang.foreign.ValueLayout.JAVA_LONG;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;
import java.util.Optional;

/**
 * Structured content of decoded text, with fields in payload order.
 *
 * @param kind recognized payload kind
 * @param fields named values in payload order
 */
public record Content(ContentKind kind, List<ContentField> fields) {
    private static final int PART_NAME = 0, PART_VALUE = 1;

    public Content {
        fields = List.copyOf(fields);
    }

    /** First value of a field. */
    public Optional<String> get(String name) {
        for (ContentField field : fields) if (field.name().equals(name)) return Optional.of(field.value());
        return Optional.empty();
    }

    /** Every value of a field, in payload order. */
    public List<String> getAll(String name) {
        List<String> values = new ArrayList<>();
        for (ContentField field : fields) if (field.name().equals(name)) values.add(field.value());
        return List.copyOf(values);
    }

    /** {@code format} is a read's format bit, or 0 for text alone. */
    static Optional<Content> parse(long format, String text, boolean gs1) {
        Native lib = Native.get();
        try (Arena arena = Arena.ofConfined()) {
            byte[] bytes = text.getBytes(StandardCharsets.UTF_8);
            MemorySegment input = arena.allocate(Math.max(1, bytes.length));
            MemorySegment.copy(bytes, 0, input, JAVA_BYTE, 0, bytes.length);
            MemorySegment handle = arena.allocate(JAVA_LONG);
            MemorySegment error = arena.allocate(Native.ERROR);
            int flag = gs1 ? 1 : 0;
            lib.check(format == 0
                    ? Native.call(lib.parseContent, input, (long) bytes.length, flag, handle, error)
                    : Native.call(lib.parseBarcodeContent, format, input, (long) bytes.length, flag, handle, error),
                    error);
            long content = handle.get(JAVA_LONG, 0);
            if (content == 0) return Optional.empty();
            try {
                MemorySegment summary = arena.allocate(Native.CONTENT_SUMMARY);
                lib.check(Native.call(lib.contentInfo, content, Native.sized(summary)));
                ContentKind kind = ContentKind.of(summary.get(JAVA_INT, Native.offset(Native.CONTENT_SUMMARY, "kind")));
                long count = summary.get(JAVA_LONG, Native.offset(Native.CONTENT_SUMMARY, "fieldCount"));
                List<ContentField> fields = new ArrayList<>();
                MemorySegment lengths = arena.allocate(Native.CONTENT_LENGTHS);
                for (long i = 0; i < count; i++) {
                    lib.check(Native.call(lib.contentField, content, i, Native.sized(lengths)));
                    long nameLength = lengths.get(JAVA_LONG, Native.offset(Native.CONTENT_LENGTHS, "nameLength"));
                    long valueLength = lengths.get(JAVA_LONG, Native.offset(Native.CONTENT_LENGTHS, "valueLength"));
                    fields.add(new ContentField(copy(lib, arena, content, i, PART_NAME, nameLength),
                            copy(lib, arena, content, i, PART_VALUE, valueLength)));
                }
                return Optional.of(new Content(kind, fields));
            } finally {
                Native.call(lib.contentDestroy, content);
            }
        }
    }

    private static String copy(Native lib, Arena arena, long content, long index, int part, long length) {
        MemorySegment out = arena.allocate(length + 1);
        lib.check(Native.call(lib.contentCopy, content, index, part, out, length + 1));
        return new String(out.asSlice(0, length).toArray(JAVA_BYTE), StandardCharsets.UTF_8);
    }
}
