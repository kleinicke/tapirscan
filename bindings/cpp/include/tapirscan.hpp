// Tapirscan for C++17: a header-only wrapper over the native C ABI.
#pragma once
#include <tapirscan.h>
#include <tapirscan/content_kind.hpp>
#include <tapirscan/format.hpp>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <optional>
#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

// The wrapper copies whole native structs, so it must agree with the header's
// layouts. Only the image holds a pointer, which makes it 44 bytes on 32-bit
// x86 and 48 bytes on every other target.
static_assert(sizeof(tapirscan_image) == 44 || sizeof(tapirscan_image) == 48, "tapirscan_image layout");
static_assert(offsetof(tapirscan_image, data) == 40, "tapirscan_image layout");
static_assert(sizeof(tapirscan_scanner_options) == 24, "tapirscan_scanner_options layout");
static_assert(offsetof(tapirscan_scanner_options, formats) == 8, "tapirscan_scanner_options layout");
static_assert(sizeof(tapirscan_scan_options) == 24, "tapirscan_scan_options layout");
static_assert(sizeof(tapirscan_summary) == 48, "tapirscan_summary layout");
static_assert(offsetof(tapirscan_summary, elapsed_ms) == 40, "tapirscan_summary layout");
static_assert(sizeof(tapirscan_barcode) == 160, "tapirscan_barcode layout");
static_assert(offsetof(tapirscan_barcode, polygon) == 8, "tapirscan_barcode layout");
static_assert(offsetof(tapirscan_barcode, composite_linear_length) == 152, "tapirscan_barcode layout");
static_assert(sizeof(tapirscan_region) == 80, "tapirscan_region layout");
static_assert(offsetof(tapirscan_region, format) == 72, "tapirscan_region layout");
static_assert(sizeof(tapirscan_content_summary) == 16, "tapirscan_content_summary layout");
static_assert(sizeof(tapirscan_content_lengths) == 24, "tapirscan_content_lengths layout");

namespace tapirscan {
/// A native failure. `code` is the C status.
class Error : public std::runtime_error {
public:
    explicit Error(std::int32_t status, const char* message = nullptr)
        : std::runtime_error(message && *message ? message : tapirscan_status_message(status)), code(status) {}
    std::int32_t code;
};

/// Work effort. Medium is the default.
enum class Mode : std::uint32_t {
    Low = TAPIRSCAN_MODE_LOW,
    Medium = TAPIRSCAN_MODE_MEDIUM,
    High = TAPIRSCAN_MODE_HIGH,
    VeryHigh = High,  ///< The former fourth mode, now the same as High.
};

/// Whether to read the adjacent two/five-digit EAN/UPC supplement.
enum class EanAddOnPolicy : std::uint32_t {
    Ignore = TAPIRSCAN_EAN_ADD_ON_IGNORE,
    Read = TAPIRSCAN_EAN_ADD_ON_READ,
    Require = TAPIRSCAN_EAN_ADD_ON_REQUIRE,
};

/// Stable name shared with the other bindings, such as "QRCode".
inline std::string_view to_string(Format format) {
    const char* name = tapirscan_format_name(static_cast<std::uint64_t>(format));
    return name ? name : "";
}

/// Stable mode name, such as "medium".
inline std::string_view to_string(Mode mode) {
    switch (mode) {
    case Mode::Low: return "low";
    case Mode::Medium: return "medium";
    case Mode::High: return "high";
    }
    return "";
}

/// Nonempty format selection. Combine formats and presets with `|`.
class Formats {
    std::uint64_t bits_;
    constexpr explicit Formats(std::uint64_t bits) : bits_(bits) {
        if (bits == 0 || (bits & ~(TAPIRSCAN_FORMATS_ALL | TAPIRSCAN_FORMATS_OPT_IN)) != 0)
            throw std::invalid_argument("empty or unsupported format selection");
    }

public:
    constexpr Formats(Format format) : Formats(static_cast<std::uint64_t>(format)) {}
    /// EAN-13, UPC-A, EAN-8 and UPC-E.
    static constexpr Formats retail() { return Formats(TAPIRSCAN_FORMATS_RETAIL); }
    /// Retail formats plus Code 128, Code 39 and ITF.
    static constexpr Formats common_1d() { return Formats(TAPIRSCAN_FORMATS_COMMON_1D); }
    /// Common linear formats plus QR Code and Data Matrix.
    static constexpr Formats common() { return Formats(TAPIRSCAN_FORMATS_COMMON); }
    /// All linear formats except the opt-in ones.
    static constexpr Formats linear() { return Formats(TAPIRSCAN_FORMATS_LINEAR); }
    /// QR Code, Data Matrix, PDF417, Aztec, MaxiCode and Micro QR.
    static constexpr Formats matrix() { return Formats(TAPIRSCAN_FORMATS_MATRIX); }
    /// GS1's formats, with the opt-in GS1 Composite; add DotCode by name.
    static constexpr Formats gs1() { return Formats(TAPIRSCAN_FORMATS_GS1); }
    /// Every format except the opt-in formats, which are selected by name.
    static constexpr Formats all() { return Formats(TAPIRSCAN_FORMATS_ALL); }
    /// A native TAPIRSCAN_FORMAT_* mask. Empty or unknown bits throw std::invalid_argument.
    static constexpr Formats from_bits(std::uint64_t bits) { return Formats(bits); }

    constexpr std::uint64_t bits() const { return bits_; }
    constexpr bool contains(Format format) const {
        return (bits_ & static_cast<std::uint64_t>(format)) != 0;
    }
    friend constexpr Formats operator|(Formats a, Formats b) { return Formats(a.bits_ | b.bits_); }
    friend constexpr bool operator==(Formats a, Formats b) { return a.bits_ == b.bits_; }
    friend constexpr bool operator!=(Formats a, Formats b) { return a.bits_ != b.bits_; }
};
constexpr Formats operator|(Format a, Format b) { return Formats(a) | Formats(b); }

/// Scanner configuration; per-image settings live in `ScanOptions`.
struct ScannerOptions {
    Mode mode = Mode::Medium;
    Formats formats = Formats::common();
    EanAddOnPolicy ean_add_on_policy = EanAddOnPolicy::Ignore;
    /// Run one scan's formats on separate threads where the host allows it.
    /// Results are identical either way; `false` suits servers that already run
    /// one scanner per core. Unset follows the process default: on unless
    /// `TAPIRSCAN_THREADS` is 0 or 1.
    std::optional<bool> parallel;
};

/// Borrowed gray8, RGB8 or RGBA8 view (alpha ignored). Keep the backing buffer
/// alive and do not reallocate it until the scan call returns. `stride` is bytes per row; 0 means tightly packed.
struct Image {
    const std::uint8_t* data = nullptr;
    std::size_t length = 0;
    std::uint64_t width = 0;
    std::uint64_t height = 0;
    std::uint32_t channels = 1;
    std::uint64_t stride = 0;

    static Image gray(const std::uint8_t* data, std::size_t length, std::uint64_t width,
                      std::uint64_t height) {
        return {data, length, width, height, 1, 0};
    }
    static Image rgb(const std::uint8_t* data, std::size_t length, std::uint64_t width,
                     std::uint64_t height) {
        return {data, length, width, height, 3, 0};
    }
    static Image rgba(const std::uint8_t* data, std::size_t length, std::uint64_t width,
                      std::uint64_t height) {
        return {data, length, width, height, 4, 0};
    }
    static Image gray(const std::vector<std::uint8_t>& pixels, std::uint64_t width,
                      std::uint64_t height) {
        return gray(pixels.data(), pixels.size(), width, height);
    }
    static Image rgb(const std::vector<std::uint8_t>& pixels, std::uint64_t width,
                     std::uint64_t height) {
        return rgb(pixels.data(), pixels.size(), width, height);
    }
    static Image rgba(const std::vector<std::uint8_t>& pixels, std::uint64_t width,
                      std::uint64_t height) {
        return rgba(pixels.data(), pixels.size(), width, height);
    }
    static Image gray(const std::vector<std::uint8_t>&&, std::uint64_t, std::uint64_t) = delete;
    static Image rgb(const std::vector<std::uint8_t>&&, std::uint64_t, std::uint64_t) = delete;
    static Image rgba(const std::vector<std::uint8_t>&&, std::uint64_t, std::uint64_t) = delete;
    Image with_stride(std::uint64_t bytes) const {
        Image image = *this;
        image.stride = bytes;
        return image;
    }
};

/// Optional overrides for one image.
struct ScanOptions {
    /// Readers for this call; empty uses the scanner's formats.
    std::optional<Formats> formats;
    bool stop_after_first = false;
};

/// Source-image pixels, origin top-left, x rightward and y downward.
struct Point {
    double x = 0;
    double y = 0;
};
using Quad = std::array<Point, 4>;

/// Enclosing integer pixel bounds of a polygon.
struct Rect {
    std::int32_t left = 0;
    std::int32_t top = 0;
    std::int32_t width = 0;
    std::int32_t height = 0;

    friend bool operator==(const Rect& a, const Rect& b) {
        return a.left == b.left && a.top == b.top && a.width == b.width && a.height == b.height;
    }
    friend bool operator!=(const Rect& a, const Rect& b) { return !(a == b); }
};

/// Multipart sequence metadata. The index is one-based.
struct StructuredAppend {
    std::uint64_t index = 0;
    std::uint64_t count = 0;
    std::optional<std::string> id;
    std::optional<std::uint8_t> parity;
};

/// The linear part of a GS1 Composite read. The text starts with the linear
/// symbol's element string, `linear_length` bytes long; the 2D component follows.
struct Composite {
    Format linear_format = Format::Ean13;
    std::uint64_t linear_length = 0;
};

/// A decoded physical instance. Equal values at distinct locations remain separate.
struct Barcode {
    std::string text;
    Format format = Format::Ean13;
    Quad polygon{};
    /// Uncalibrated, reader-specific evidence; used by `ScanResult::best`.
    std::uint64_t support = 0;
    /// Original decoded bytes where the reader reports them.
    std::optional<std::vector<std::uint8_t>> payload_bytes;
    std::optional<std::string> ean_add_on;
    std::optional<bool> gs1;
    std::optional<bool> reader_initialization;
    std::optional<StructuredAppend> structured_append;
    /// Codabar start and stop characters (A to D) in reading order, such as "AB";
    /// `text` omits them. Absent for other formats.
    std::optional<std::string> codabar_start_stop;
    /// Present for GS1 Composite reads.
    std::optional<Composite> composite;
    /// The ISO/IEC 15424 identifier such as "]C1", which tells a receiver of `text` its
    /// symbology and whether it is GS1 data. Absent for formats without a code of their own.
    /// "]E0" needs 13 digits, also for UPC-A and UPC-E: see docs/FORMATS.md.
    std::optional<std::string> symbology_identifier;

    /// Enclosing integer pixel bounds: floor of the minimum to ceil of the maximum,
    /// never starting below 0.
    Rect rect() const;
};

namespace detail {
/// A zeroed native output structure with its size set, as the C ABI requires.
template <class T>
T sized() {
    T value{};
    value.struct_size = sizeof(T);
    return value;
}

inline const Barcode* best(const std::vector<Barcode>& barcodes) {
    const Barcode* winner = nullptr;
    for (const auto& barcode : barcodes)
        if (!winner || barcode.support > winner->support) winner = &barcode;
    return winner;
}
}  // namespace detail

/// A localized region without an accepted decode; format is empty when unknown.
struct UndecodedRegion {
    std::optional<Format> format;
    Quad polygon{};
};

/// Decoded values and their source-image locations, owned by the caller.
struct ScanResult {
    std::vector<Barcode> barcodes;
    /// Highest support, keeping the first read on ties; null when empty. Support is
    /// uncalibrated evidence, not confidence. Temporaries are rejected to avoid dangling pointers.
    const Barcode* best() const& { return detail::best(barcodes); }
    const Barcode* best() const&& = delete;
    /// Decoded text of every barcode, in scanner order.
    std::vector<std::string> values() const {
        std::vector<std::string> values;
        values.reserve(barcodes.size());
        for (const auto& barcode : barcodes) values.push_back(barcode.text);
        return values;
    }
};

/// Work status and diagnostic evidence in addition to decoded barcodes.
struct InspectionResult : ScanResult {
    /// Localized but unread regions. They are candidates, not proven barcodes.
    std::vector<UndecodedRegion> undecoded;
    std::uint64_t width = 0;
    std::uint64_t height = 0;
    Mode mode = Mode::Medium;
    double elapsed_ms = 0;
    /// Unstable engine diagnostics JSON from inspection.
    std::string diagnostics;

};

namespace detail {
inline void check(std::int32_t status) {
    if (status != TAPIRSCAN_OK) throw Error(status);
}
inline Quad quad(const tapirscan_point (&points)[4]) {
    return {Point{points[0].x, points[0].y}, Point{points[1].x, points[1].y},
            Point{points[2].x, points[2].y}, Point{points[3].x, points[3].y}};
}
inline std::optional<bool> tristate(std::int32_t value) {
    return value < 0 ? std::nullopt : std::optional<bool>(value != 0);
}
inline std::string copy(tapirscan_result result, std::uint64_t index, tapirscan_field field,
                        std::uint64_t length) {
    std::string value(static_cast<std::size_t>(length) + 1, '\0');
    check(tapirscan_result_copy(result, index, field,
                                reinterpret_cast<std::uint8_t*>(value.data()), value.size()));
    value.pop_back();
    return value;
}
inline std::optional<std::string> optional_copy(tapirscan_result result, std::uint64_t index,
                                                tapirscan_field field, std::uint64_t length) {
    if (length == TAPIRSCAN_ABSENT) return std::nullopt;
    return copy(result, index, field, length);
}

/// Owns a native result handle until its contents are copied.
class Result {
    tapirscan_result handle_;

public:
    explicit Result(tapirscan_result handle) : handle_(handle) {}
    ~Result() { tapirscan_result_destroy(handle_); }
    Result(const Result&) = delete;
    Result& operator=(const Result&) = delete;

    std::vector<Barcode> barcodes() const {
        std::uint64_t count = 0;
        check(tapirscan_result_count(handle_, &count));
        std::vector<Barcode> barcodes;
        barcodes.reserve(static_cast<std::size_t>(count));
        for (std::uint64_t i = 0; i < count; ++i) {
            auto b = sized<tapirscan_barcode>();
            check(tapirscan_result_barcode(handle_, i, &b));
            Barcode barcode;
            barcode.text = copy(handle_, i, TAPIRSCAN_FIELD_TEXT, b.text_length);
            barcode.format = static_cast<Format>(b.format);
            barcode.polygon = quad(b.polygon);
            barcode.support = b.support;
            if (auto bytes = optional_copy(handle_, i, TAPIRSCAN_FIELD_PAYLOAD_BYTES,
                                           b.payload_bytes_length)) {
                barcode.payload_bytes.emplace(bytes->begin(), bytes->end());
            }
            barcode.ean_add_on =
                optional_copy(handle_, i, TAPIRSCAN_FIELD_EAN_ADD_ON, b.ean_add_on_length);
            barcode.gs1 = tristate(b.gs1);
            barcode.reader_initialization = tristate(b.reader_initialization);
            if (b.structured_append_count > 0) {
                StructuredAppend append;
                append.index = b.structured_append_index;
                append.count = b.structured_append_count;
                append.id = optional_copy(handle_, i, TAPIRSCAN_FIELD_STRUCTURED_APPEND_ID,
                                          b.structured_append_id_length);
                if (b.structured_append_parity >= 0) {
                    append.parity = static_cast<std::uint8_t>(b.structured_append_parity);
                }
                barcode.structured_append = std::move(append);
            }
            barcode.codabar_start_stop =
                optional_copy(handle_, i, TAPIRSCAN_FIELD_CODABAR_START_STOP,
                              b.format == TAPIRSCAN_FORMAT_CODABAR ? 2 : TAPIRSCAN_ABSENT);
            if (b.composite_linear_format != 0) {
                barcode.composite = Composite{static_cast<Format>(b.composite_linear_format),
                                              b.composite_linear_length};
            }
            // Three characters, without a length field: a failed copy means none.
            std::uint8_t identifier[4];
            if (tapirscan_result_copy(handle_, i, TAPIRSCAN_FIELD_SYMBOLOGY_IDENTIFIER, identifier,
                                      sizeof identifier) == TAPIRSCAN_OK) {
                barcode.symbology_identifier.emplace(identifier, identifier + 3);
            }
            barcodes.push_back(std::move(barcode));
        }
        return barcodes;
    }

    InspectionResult read() const {
        auto info = sized<tapirscan_summary>();
        check(tapirscan_result_info(handle_, &info));
        InspectionResult result;
        result.barcodes = barcodes();
        result.width = info.width;
        result.height = info.height;
        result.mode = static_cast<Mode>(info.mode);
        result.elapsed_ms = info.elapsed_ms;
        result.undecoded.reserve(static_cast<std::size_t>(info.undecoded_count));
        for (std::uint64_t i = 0; i < info.undecoded_count; ++i) {
            auto r = sized<tapirscan_region>();
            check(tapirscan_result_undecoded(handle_, i, &r));
            UndecodedRegion region;
            if (r.format != 0) region.format = static_cast<Format>(r.format);
            region.polygon = quad(r.polygon);
            result.undecoded.push_back(region);
        }
        {
            std::uint64_t length = 0;
            check(tapirscan_result_json_length(handle_, &length));
            std::string json(static_cast<std::size_t>(length) + 1, '\0');
            check(tapirscan_result_copy_json(handle_, reinterpret_cast<std::uint8_t*>(json.data()),
                                             json.size()));
            json.pop_back();
            result.diagnostics = std::move(json);
        }
        return result;
    }
};
}  // namespace detail

namespace detail {
/// Saturating conversion: out-of-range values clamp, NaN becomes 0.
inline std::int32_t saturate(double value) {
    constexpr double low = std::numeric_limits<std::int32_t>::min();
    constexpr double high = std::numeric_limits<std::int32_t>::max();
    if (std::isnan(value)) return 0;
    if (value <= low) return std::numeric_limits<std::int32_t>::min();
    if (value >= high) return std::numeric_limits<std::int32_t>::max();
    return static_cast<std::int32_t>(value);
}
}  // namespace detail

inline Rect Barcode::rect() const {
    double left = polygon[0].x, top = polygon[0].y, right = left, bottom = top;
    for (const auto& p : polygon) {
        left = p.x < left ? p.x : left;
        top = p.y < top ? p.y : top;
        right = p.x > right ? p.x : right;
        bottom = p.y > bottom ? p.y : bottom;
    }
    left = std::max(std::floor(left), 0.0);
    top = std::max(std::floor(top), 0.0);
    right = std::max(std::ceil(right), 0.0);
    bottom = std::max(std::ceil(bottom), 0.0);
    // Saturate, so barcodes built by callers with extreme coordinates cannot overflow.
    return {detail::saturate(left), detail::saturate(top), detail::saturate(right - left),
            detail::saturate(bottom - top)};
}

/// A reusable scanner. Scans on one scanner serialize; separate scanners run
/// concurrently. Create once and reuse it across images.
class Scanner {
    tapirscan_scanner handle_ = 0;
    ScannerOptions options_;

public:
    explicit Scanner(ScannerOptions options = {}) : options_(options) {
        const auto abi = tapirscan_abi_version();
        if (abi != TAPIRSCAN_ABI_VERSION) {
            throw std::runtime_error("Native ABI mismatch: expected " +
                                     std::to_string(TAPIRSCAN_ABI_VERSION) + ", got " +
                                     std::to_string(abi) + ". Rebuild the native library.");
        }
        const tapirscan_scanner_options native{sizeof(tapirscan_scanner_options),
                                               static_cast<std::uint32_t>(options.mode),
                                               options.formats.bits(),
                                               static_cast<std::uint32_t>(options.ean_add_on_policy),
                                               options.parallel ? (*options.parallel ? TAPIRSCAN_PARALLEL_ON : TAPIRSCAN_PARALLEL_OFF)
                                                                : TAPIRSCAN_PARALLEL_DEFAULT};
        tapirscan_error error{};
        auto status = tapirscan_scanner_create(&native, &handle_, &error);
        if (status != TAPIRSCAN_OK) throw Error(status, error.message);
    }
    ~Scanner() {
        if (handle_) tapirscan_scanner_destroy(handle_);
    }
    Scanner(const Scanner&) = delete;
    Scanner& operator=(const Scanner&) = delete;
    Scanner(Scanner&& other) noexcept
        : handle_(std::exchange(other.handle_, 0)), options_(other.options_) {}
    Scanner& operator=(Scanner&& other) noexcept {
        if (this != &other) {
            if (handle_) tapirscan_scanner_destroy(handle_);
            handle_ = std::exchange(other.handle_, 0);
            options_ = other.options_;
        }
        return *this;
    }

    const ScannerOptions& options() const noexcept { return options_; }

    /// Scan one image. No detection is a successful empty result.
    ScanResult scan(const Image& image, const ScanOptions& options = {}) const {
        return {run(image, options, false).barcodes()};
    }

    /// Inspect one image, including unread regions and diagnostics.
    InspectionResult inspect(const Image& image, const ScanOptions& options = {}) const {
        return run(image, options, true).read();
    }

private:
    detail::Result run(const Image& image, const ScanOptions& options, bool inspect) const {
        if (!handle_) throw std::logic_error("Scanner was moved from");
        const tapirscan_image native_image{sizeof(tapirscan_image), image.channels, image.length,
                                           image.width, image.height, image.stride, image.data};
        const tapirscan_scan_options native{sizeof(tapirscan_scan_options), 0,
                                            options.formats ? options.formats->bits() : 0u, options.stop_after_first ? 1u : 0u};
        tapirscan_result result = 0;
        tapirscan_error error{};
        auto status = (inspect ? tapirscan_inspect : tapirscan_scan)(handle_, &native_image, &native, &result, &error);
        if (status != TAPIRSCAN_OK) throw Error(status, error.message);
        return detail::Result(result);
    }
};

/// Scan one image with a temporary scanner. Reuse a `Scanner` for many images.
inline ScanResult scan(const Image& image, const ScannerOptions& scanner = {},
                       const ScanOptions& options = {}) {
    return Scanner(scanner).scan(image, options);
}
/// Inspect one image with a temporary scanner.
inline InspectionResult inspect(const Image& image, const ScannerOptions& scanner = {}, const ScanOptions& options = {}) {
    return Scanner(scanner).inspect(image, options);
}

/// Stable name shared with the other bindings, such as "WiFi".
inline std::string_view to_string(ContentKind kind) {
    const char* name = tapirscan_content_kind_name(static_cast<std::uint32_t>(kind));
    return name ? name : "";
}

/// One named value; names repeat where the payload repeats them.
/// Preview workflow selection. Single finishes on first acceptance; list finishes explicitly.
enum class ScanSessionMode { Single, List };

/// Accepted units of an exact format and text, not a count of physical objects.
struct ScanEntry {
    Format format = Format::Ean13;
    std::string text;
    std::uint64_t quantity = 1;
};

/// Preview acceptance state over decoded results. It owns no scanner, camera,
/// storage or UI. Use one thread per session.
class ScanSession {
public:
    explicit ScanSession(ScanSessionMode mode = ScanSessionMode::Single) noexcept : mode_(mode) {}

    ScanSessionMode mode() const noexcept { return mode_; }
    bool finished() const noexcept { return finished_; }
    bool can_undo() const noexcept { return !finished_ && !history_.empty(); }
    /// Snapshot in first-acceptance order, independent of later edits.
    std::vector<ScanEntry> entries() const { return entries_; }

    /// Accepts one unit; false for a duplicate or a finished session. Set `repeat`
    /// only for a deliberate user action, never for every camera frame.
    bool accept(const Barcode& barcode, bool repeat = false) {
        return accept(barcode.format, barcode.text, repeat);
    }
    bool accept(Format format, std::string_view text, bool repeat = false) {
        if (finished_) return false;
        const auto at = find(format, text);
        if (at != entries_.size() && !repeat) return false;
        history_.emplace_back(format, std::string(text));
        if (at == entries_.size())
            entries_.push_back(ScanEntry{format, std::string(text), 1});
        else
            ++entries_[at].quantity;
        finished_ = mode_ == ScanSessionMode::Single;
        return true;
    }
    /// Reverses the latest accepted unit; false when empty or finished.
    bool undo() {
        if (!can_undo()) return false;
        const auto at = find(history_.back().first, history_.back().second);
        history_.pop_back();
        if (entries_[at].quantity == 1)
            entries_.erase(entries_.begin() + static_cast<std::ptrdiff_t>(at));
        else
            --entries_[at].quantity;
        return true;
    }
    /// Locks acceptance and returns a snapshot. Does not stop a camera.
    std::vector<ScanEntry> finish() {
        finished_ = true;
        return entries_;
    }
    /// Begins an empty session in the same mode.
    void reset() noexcept {
        entries_.clear();
        history_.clear();
        finished_ = false;
    }

private:
    std::size_t find(Format format, std::string_view text) const noexcept {
        std::size_t at = 0;
        while (at != entries_.size() &&
               !(entries_[at].format == format && entries_[at].text == text))
            ++at;
        return at;
    }

    ScanSessionMode mode_;
    bool finished_ = false;
    std::vector<ScanEntry> entries_;
    std::vector<std::pair<Format, std::string>> history_;
};

struct ContentField {
    std::string name;
    std::string value;
};

/// Structured content of decoded text, with fields in payload order.
struct Content {
    ContentKind kind{};
    std::vector<ContentField> fields;

    /// First value of a field, or empty when absent.
    std::optional<std::string> get(std::string_view name) const {
        for (const auto& field : fields)
            if (field.name == name) return field.value;
        return std::nullopt;
    }
    /// Every value of a field, in payload order.
    std::vector<std::string> get_all(std::string_view name) const {
        std::vector<std::string> values;
        for (const auto& field : fields)
            if (field.name == name) values.push_back(field.value);
        return values;
    }
};

namespace detail {
/// `format` is a read's format bit, or 0 for text alone.
inline std::optional<Content> parse_content(std::uint64_t format, std::string_view text, bool gs1) {
    tapirscan_content handle = 0;
    tapirscan_error error{};
    const auto* data = reinterpret_cast<const std::uint8_t*>(text.data());
    auto status = format == 0
        ? tapirscan_parse_content(data, text.size(), gs1 ? 1 : 0, &handle, &error)
        : tapirscan_parse_barcode_content(format, data, text.size(), gs1 ? 1 : 0, &handle, &error);
    if (status != TAPIRSCAN_OK) throw Error(status, error.message);
    if (handle == 0) return std::nullopt;
    struct Guard {
        tapirscan_content handle;
        ~Guard() { tapirscan_content_destroy(handle); }
    } guard{handle};
    auto info = sized<tapirscan_content_summary>();
    detail::check(tapirscan_content_info(handle, &info));
    Content content;
    content.kind = static_cast<ContentKind>(info.kind);
    content.fields.reserve(static_cast<std::size_t>(info.field_count));
    auto copy = [&](std::uint64_t index, std::uint32_t part, std::uint64_t length) {
        std::string value(static_cast<std::size_t>(length) + 1, '\0');
        detail::check(tapirscan_content_copy(handle, index, part,
                                             reinterpret_cast<std::uint8_t*>(value.data()), value.size()));
        value.pop_back();
        return value;
    };
    for (std::uint64_t i = 0; i < info.field_count; ++i) {
        auto lengths = sized<tapirscan_content_lengths>();
        detail::check(tapirscan_content_field(handle, i, &lengths));
        content.fields.push_back({copy(i, TAPIRSCAN_CONTENT_FIELD_NAME, lengths.name_length),
                                  copy(i, TAPIRSCAN_CONTENT_FIELD_VALUE, lengths.value_length)});
    }
    return content;
}
}  // namespace detail

/// Structured content of decoded text, or empty for plain text. `gs1` is the
/// barcode's GS1 flag. See docs/CONTENT.md.
inline std::optional<Content> parse_content(std::string_view text, bool gs1 = false) {
    return detail::parse_content(0, text, gs1);
}

/// Structured content of a decoded barcode, using its format, text and GS1
/// flag. The format settles text that is ambiguous alone, such as an ITF-14
/// GTIN or a Deutsche Post Leitcode.
inline std::optional<Content> parse_content(const Barcode& barcode) {
    return detail::parse_content(static_cast<std::uint64_t>(barcode.format), barcode.text,
                                 barcode.gs1.value_or(false));
}
}  // namespace tapirscan
