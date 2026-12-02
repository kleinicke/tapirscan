import TapirscanC

/// One named value; names repeat where the payload repeats them.
public struct ContentField: Equatable, Sendable {
    /// GS1 application identifier such as `"01"`, otherwise a camelCase name such as `"ssid"`.
    public let name: String
    public let value: String
}

/// Structured content of decoded text, with fields in payload order.
public struct Content: Equatable, Sendable {
    public let kind: ContentKind
    public let fields: [ContentField]

    /// First value of a field.
    public subscript(name: String) -> String? { fields.first { $0.name == name }?.value }

    /// Every value of a field, in payload order.
    public func all(_ name: String) -> [String] { fields.filter { $0.name == name }.map(\.value) }
}

/// Structured content of decoded text, or `nil` for plain text. `gs1` parses the
/// text as a GS1 element string. See docs/CONTENT.md.
public func parseContent(_ text: String, gs1: Bool = false) throws -> Content? {
    try parseContent(format: 0, text, gs1: gs1)
}

/// `format` is a read's format bit, or 0 for text alone.
private func parseContent(format: UInt64, _ text: String, gs1: Bool) throws -> Content? {
    let bytes = Array(text.utf8)
    var handle = tapirscan_content()
    var error = tapirscan_error()
    let flag: Int32 = gs1 ? 1 : 0
    let status = format == 0
        ? tapirscan_parse_content(bytes, UInt64(bytes.count), flag, &handle, &error)
        : tapirscan_parse_barcode_content(format, bytes, UInt64(bytes.count), flag, &handle, &error)
    guard status == 0 else { throw TapirscanError(status: status, error: &error) }
    guard handle != 0 else { return nil }
    defer { tapirscan_content_destroy(handle) }
    var summary = tapirscan_content_summary()
    summary.struct_size = structSize(tapirscan_content_summary.self)
    try check(tapirscan_content_info(handle, &summary))
    guard let kind = ContentKind(rawValue: summary.kind) else {
        throw TapirscanError.unknown("content kind", summary.kind)
    }
    func copy(_ index: UInt64, _ part: UInt32, _ length: UInt64) throws -> String {
        var buffer = [UInt8](repeating: 0, count: Int(length) + 1)
        try check(tapirscan_content_copy(handle, index, part, &buffer, UInt64(buffer.count)))
        return String(decoding: buffer.dropLast(), as: UTF8.self)
    }
    var fields: [ContentField] = []
    for index in 0..<summary.field_count {
        var lengths = tapirscan_content_lengths()
        lengths.struct_size = structSize(tapirscan_content_lengths.self)
        try check(tapirscan_content_field(handle, index, &lengths))
        fields.append(ContentField(
            name: try copy(index, TAPIRSCAN_CONTENT_FIELD_NAME, lengths.name_length),
            value: try copy(index, TAPIRSCAN_CONTENT_FIELD_VALUE, lengths.value_length)
        ))
    }
    return Content(kind: kind, fields: fields)
}

/// Structured content of a decoded barcode, using its format, text and GS1 flag.
/// The format settles text that is ambiguous alone, such as an ITF-14 GTIN or a
/// Deutsche Post Leitcode.
public func parseContent(_ barcode: Barcode) throws -> Content? {
    try parseContent(format: barcode.format.rawValue, barcode.text, gs1: barcode.gs1 ?? false)
}
