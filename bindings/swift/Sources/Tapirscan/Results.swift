/// A point in source-image pixels, origin top-left, x rightward and y downward.
public struct Point: Equatable, Sendable {
    public let x: Double
    public let y: Double
}

/// Enclosing integer pixel bounds of a polygon.
public struct Rect: Equatable, Sendable {
    public let left: Int
    public let top: Int
    public let width: Int
    public let height: Int
}

/// Multipart sequence metadata. The index is one-based; sequences are not assembled.
public struct StructuredAppend: Equatable, Sendable {
    public let index: Int
    public let count: Int
    public let id: String?
    public let parity: Int?
}

/// The parts of a GS1 Composite read. The text starts with the linear symbol's
/// element string, `linearLength` characters long; the 2D component's element
/// string follows.
public struct Composite: Equatable, Sendable {
    public let linearFormat: Format
    public let linearLength: Int
}

/// A decoded physical instance. Equal values at distinct locations remain separate.
public struct Barcode: Equatable, Sendable {
    public let text: String
    public let format: Format
    /// Four corners in source-image pixels.
    public let polygon: [Point]
    /// Uncalibrated, reader-specific evidence used by `best`.
    public let support: UInt64
    /// Original decoded bytes where the reader reports them.
    public let payloadBytes: [UInt8]?
    /// The adjacent EAN/UPC supplement, when read.
    public let eanAddOn: String?
    /// Whether the reader identified GS1 data; `nil` when it does not report it.
    public let gs1: Bool?
    /// Whether the symbol programs the reader; `nil` when the reader does not report it.
    public let readerInitialization: Bool?
    public let structuredAppend: StructuredAppend?
    /// Codabar start and stop characters (A to D) in reading order, such as `"AB"`;
    /// `text` omits them. `nil` for other formats.
    public let codabarStartStop: String?
    /// The parts of a GS1 Composite read; `nil` for other reads.
    public let composite: Composite?
    /// The ISO/IEC 15424 identifier such as `"]C1"`, which tells a receiver of `text` its
    /// symbology and whether it is GS1 data; `nil` for formats without a code of their own.
    /// `"]E0"` needs 13 digits, also for UPC-A and UPC-E: see `docs/FORMATS.md`.
    public let symbologyIdentifier: String?

    /// Enclosing integer pixel bounds, from floor(minimum) to ceil(maximum), never starting below 0.
    public var rect: Rect {
        guard let minX = polygon.map(\.x).min(), let maxX = polygon.map(\.x).max(),
              let minY = polygon.map(\.y).min(), let maxY = polygon.map(\.y).max()
        else { return Rect(left: 0, top: 0, width: 0, height: 0) }
        let left = max(0, Int(minX.rounded(.down))), top = max(0, Int(minY.rounded(.down)))
        return Rect(
            left: left, top: top,
            width: max(0, Int(maxX.rounded(.up))) - left, height: max(0, Int(maxY.rounded(.up))) - top
        )
    }

    /// Structured content of `text`, or `nil` for plain text; the same as `parseContent(self)`.
    public var content: Content? {
        get throws { try parseContent(self) }
    }
}

/// A localized region without an accepted decode; a candidate, not a proven barcode.
public struct UndecodedRegion: Equatable, Sendable {
    public let format: Format?
    public let polygon: [Point]
}

private func highestSupport(_ barcodes: [Barcode]) -> Barcode? {
    var winner: Barcode?
    for barcode in barcodes {
        if let current = winner, barcode.support <= current.support { continue }
        winner = barcode
    }
    return winner
}

/// Decoded values and their source-image locations, valid after the scanner is released.
public struct ScanResult: Equatable, Sendable {
    public let barcodes: [Barcode]

    /// Decoded text in scanner order, including repeated values.
    public var values: [String] { barcodes.map(\.text) }

    /// Highest support, keeping the first read on ties; `nil` when nothing was decoded.
    public var best: Barcode? { highestSupport(barcodes) }
}

/// Scan output plus unread regions and diagnostics.
public struct InspectionResult: Equatable, Sendable {
    public let barcodes: [Barcode]
    /// Localized but unread regions.
    public let undecoded: [UndecodedRegion]
    /// Size of the supplied image in pixels.
    public let width: Int
    public let height: Int
    public let mode: Mode
    public let elapsedMs: Double
    /// Unstable engine diagnostics as JSON text.
    public let diagnostics: String

    public var values: [String] { barcodes.map(\.text) }
    public var best: Barcode? { highestSupport(barcodes) }
}
