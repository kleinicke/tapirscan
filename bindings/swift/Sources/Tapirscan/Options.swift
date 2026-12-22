/// Effort mode; `medium` is the default.
public enum Mode: UInt32, CaseIterable, Sendable, CustomStringConvertible {
    /// Least work, intended for clear images and inexpensive retries.
    case low = 0
    /// Default balance of work and recovery.
    case medium
    /// Everything `medium` does, then again on altered copies of the image: a few more
    /// codes in difficult images for two to three times the time.
    case high

    /// The former fourth mode, now the same as `high`.
    public static let veryHigh = Mode.high

    /// Stable name shared with the other language bindings, such as `"medium"`.
    public var name: String {
        switch self {
        case .low: "low"
        case .medium: "medium"
        case .high: "high"
        }
    }

    public var description: String { name }
}

/// Whether to read the adjacent two- or five-digit EAN/UPC supplement.
public enum EanAddOnPolicy: UInt32, Sendable {
    /// Decode the main retail value without searching for a supplement (default).
    case ignore = 0
    /// Read a supplement when possible; keep the main value if none is readable.
    case read
    /// Return retail reads only with a readable supplement; other formats are unaffected.
    case require
}

/// Scanner configuration, fixed when the scanner is created. Medium effort,
/// common formats and ignored supplements by default.
public struct ScannerOptions: Equatable, Sendable {
    public var mode: Mode
    public var formats: Formats
    public var eanAddOnPolicy: EanAddOnPolicy
    /// Run one scan's formats on separate threads; results are identical either way.
    /// `nil` follows the process default: on unless `TAPIRSCAN_THREADS` is 0 or 1.
    public var parallel: Bool?

    public init(
        mode: Mode = .medium,
        formats: Formats = .common,
        eanAddOnPolicy: EanAddOnPolicy = .ignore,
        parallel: Bool? = nil
    ) {
        self.mode = mode
        self.formats = formats
        self.eanAddOnPolicy = eanAddOnPolicy
        self.parallel = parallel
    }
}

/// Optional overrides for one image.
public struct ScanOptions: Equatable, Sendable {
    /// Readers for this call; `nil` uses the scanner's formats. An empty set is an error.
    public var formats: Formats?

    public var stopAfterFirst: Bool

    public init(formats: Formats? = nil, stopAfterFirst: Bool = false) {
        self.stopAfterFirst = stopAfterFirst
        self.formats = formats
    }

    func mask() throws -> UInt64 {
        guard let formats else { return 0 }
        guard !formats.isEmpty else { throw TapirscanError.invalidInput("formats must not be empty") }
        return formats.rawValue
    }
}
