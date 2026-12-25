import CoreGraphics
import CoreVideo
import TapirscanC
import XCTest
@testable import Tapirscan

/// A clean horizontal EAN-13 with three-pixel modules and a quiet zone, as gray pixels.
private func ean13(_ text: String) -> (pixels: [UInt8], width: Int, height: Int) {
    let l = ["0001101", "0011001", "0010011", "0111101", "0100011",
             "0110001", "0101111", "0111011", "0110111", "0001011"]
    let parity = ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG",
                  "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"]
    let digits = text.compactMap { Int(String($0)) }
    let invert = { (bits: String) in String(bits.map { $0 == "0" ? "1" : "0" }) }
    var bits = "101"
    for (i, d) in digits[1...6].enumerated() {
        let pattern = parity[digits[0]][parity[digits[0]].index(parity[digits[0]].startIndex, offsetBy: i)]
        bits += pattern == "L" ? l[d] : String(invert(l[d]).reversed())
    }
    bits += "01010"
    for d in digits[7...12] { bits += invert(l[d]) }
    bits += "101"
    let module = 3, quiet = 12 * module, height = 120
    let width = bits.count * module + 2 * quiet
    var pixels = [UInt8](repeating: 255, count: width * height)
    for (i, bit) in bits.enumerated() where bit == "1" {
        for y in 10..<(height - 10) {
            for x in 0..<module { pixels[y * width + quiet + i * module + x] = 0 }
        }
    }
    return (pixels, width, height)
}

/// Codabar characters as bar/space/bar/space/bar/space/bar; "1" is wide.
private let codabarPatterns: [Character: String] = [
    "0": "0000011", "1": "0000110", "2": "0001001", "3": "1100000", "4": "0010010",
    "5": "1000010", "6": "0100001", "7": "0100100", "8": "0110000", "9": "1001000",
    "-": "0001100", "$": "0011000", ":": "1000101", "/": "1010001", ".": "1010100",
    "+": "0010101", "A": "0011010", "B": "0101001", "C": "0001011", "D": "0001110",
]

/// (start, data, stop) as `CODABAR_SYMBOLS` in scripts/fixture_data.py.
private let codabarSymbols = [("A", "123456", "B"), ("C", "40156", "D"), ("D", "7-$:/.+9", "A")]

/// Codabar symbols stacked in 120-pixel bands of gray pixels, as scripts/fixture_data.py draws them.
private func codabar() -> (pixels: [UInt8], width: Int, height: Int) {
    let width = 480, band = 120
    var pixels = [UInt8](repeating: 255, count: width * band * codabarSymbols.count)
    for (row, (start, data, stop)) in codabarSymbols.enumerated() {
        var x = 40
        for character in start + data + stop {
            let pattern = codabarPatterns[character]!
            // Narrow elements are 2 px, wide 5 px; a narrow gap separates characters.
            for (i, wide) in (pattern + "0").enumerated() {
                let size = wide == "1" ? 5 : 2
                if i % 2 == 0 && i < pattern.count {
                    for y in (row * band + 20)..<(row * band + 100) {
                        for dx in 0..<size { pixels[y * width + x + dx] = 0 }
                    }
                }
                x += size
            }
        }
    }
    return (pixels, width, band * codabarSymbols.count)
}

final class TapirscanTests: XCTestCase {
    let text = "4006381333931"

    func testScansGrayPixelsAndReusesTheScanner() throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner(options: ScannerOptions(formats: [.ean13, .qrCode]))
        for _ in 0..<3 {
            let result = try scanner.scan(pixels, width: width, height: height, channels: 1)
            XCTAssertEqual(result.values, [text])
            let barcode = try XCTUnwrap(result.best)
            XCTAssertEqual(barcode.format, .ean13)
            XCTAssertEqual(barcode.polygon.count, 4)
            XCTAssertNil(barcode.eanAddOn)
            XCTAssertNil(barcode.structuredAppend)
            XCTAssertNil(barcode.composite)
            XCTAssertNil(try barcode.content)
            let rect = barcode.rect
            XCTAssertTrue(rect.left >= 0 && rect.top >= 0 && rect.width > 0 && rect.height > 0)
            XCTAssertTrue(rect.left + rect.width <= width && rect.top + rect.height <= height)
        }
        let blank = [UInt8](repeating: 255, count: width * height)
        let empty = try scanner.scan(blank, width: width, height: height, channels: 1)
        XCTAssertTrue(empty.barcodes.isEmpty)
        XCTAssertNil(empty.best)
    }

    func testPerCallFormatsOverrideTheScannerFormats() throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner(options: ScannerOptions(formats: .qrCode))
        XCTAssertEqual(scanner.options.formats, .qrCode)
        XCTAssertTrue(try scanner.scan(pixels, width: width, height: height, channels: 1).barcodes.isEmpty)
        let override = ScanOptions(formats: .ean13)
        XCTAssertEqual(
            try scanner.scan(pixels, width: width, height: height, channels: 1, options: override).values,
            [text])
        // The override is per call: the scanner's own formats apply again afterwards.
        XCTAssertTrue(try scanner.scan(pixels, width: width, height: height, channels: 1).barcodes.isEmpty)
        XCTAssertThrowsError(try scanner.scan(
            pixels, width: width, height: height, channels: 1, options: ScanOptions(formats: []))
        ) { XCTAssertEqual(($0 as? TapirscanError)?.code, .invalidInput) }
    }

    func testStopAfterFirstIsPerImage() throws {
        let (pixels, width, height) = ean13(text)
        let pair = pixels + Array(repeating: UInt8(255), count: pixels.count) + pixels
        let scanner = try BarcodeScanner(options: ScannerOptions(formats: .ean13))
        let first = try scanner.inspect(pair, width: width, height: 3 * height, channels: 1,
                                        options: ScanOptions(stopAfterFirst: true))
        XCTAssertEqual(first.values, [text])
        XCTAssertEqual(try scanner.scan(pair, width: width, height: 3 * height, channels: 1).barcodes.count, 2)
    }

    func testReportsCodabarStartAndStopCharacters() throws {
        let (pixels, width, height) = codabar()
        let scanner = try BarcodeScanner(options: ScannerOptions(formats: .codabar))
        let barcodes = try scanner.scan(pixels, width: width, height: height, channels: 1).barcodes
        XCTAssertEqual(
            Set(barcodes.map { "\($0.text) \($0.codabarStartStop ?? "nil")" }),
            Set(codabarSymbols.map { "\($0.1) \($0.0)\($0.2)" }))
        XCTAssertEqual(Set(barcodes.map(\.symbologyIdentifier)), ["]F0"])
        let (ean, eanWidth, eanHeight) = ean13(text)
        let retail = try BarcodeScanner().scan(ean, width: eanWidth, height: eanHeight, channels: 1)
        XCTAssertNil(try XCTUnwrap(retail.best).codabarStartStop)
    }

    func testRm4sccAboveBit31RoundTrips() throws {
        // "W1J0TR01" and its check character: Ascender, Descender, Full or Tracker bars.
        let bars = Array("AAFDTTDAFADTFTTFFFDATFTADTTFFTDAFAFDTF")
        let (width, height) = (12 * bars.count + 40, 64)
        var pixels = [UInt8](repeating: 255, count: width * height)
        for (i, bar) in bars.enumerated() {
            let top = "AF".contains(bar) ? 12 : 26, bottom = "DF".contains(bar) ? 52 : 38
            for y in top..<bottom {
                for x in (20 + 12 * i)..<(26 + 12 * i) { pixels[y * width + x] = 0 }
            }
        }
        XCTAssertEqual(Format.rm4scc.rawValue, 1 << 32)
        let scanner = try BarcodeScanner()
        XCTAssertTrue(try scanner.scan(pixels, width: width, height: height, channels: 1).barcodes.isEmpty)
        let read = try XCTUnwrap(
            try scanner.scan(
                pixels, width: width, height: height, channels: 1, options: ScanOptions(formats: .rm4scc)
            ).best)
        XCTAssertEqual(read.format, .rm4scc)
        XCTAssertEqual(read.text, "W1J0TR01")
    }

    func testNegativeStrideIsInvalidInput() throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner()
        XCTAssertThrowsError(try scanner.scan(pixels, width: width, height: height, channels: 1, stride: -width)) {
            XCTAssertEqual(($0 as? TapirscanError)?.code, .invalidInput)
        }
        XCTAssertThrowsError(try scanner.inspect(pixels, width: width, height: height, channels: 1, stride: -1)) {
            XCTAssertEqual(($0 as? TapirscanError)?.code, .invalidInput)
        }
    }

    func testParallelOptionLeavesResultsUnchanged() throws {
        let (pixels, width, height) = ean13(text)
        let formats: Formats = [.ean13, .qrCode, .dataMatrix]
        let reads = try [false, true].map { parallel in
            try BarcodeScanner(options: ScannerOptions(formats: formats, parallel: parallel))
                .scan(pixels, width: width, height: height, channels: 1).values
        }
        XCTAssertEqual(reads, [[text], [text]])
        XCTAssertTrue(ScannerOptions().parallel)
        // Native options whose parallel field is left zero keep the default.
        var native = tapirscan_scanner_options()
        native.mode = Mode.medium.rawValue
        native.formats = Formats.ean13.rawValue
        XCTAssertEqual(native.parallel, TAPIRSCAN_PARALLEL_DEFAULT.rawValue)
        var handle = tapirscan_scanner()
        // The library rejects a struct whose size the caller did not set.
        XCTAssertEqual(
            tapirscan_scanner_create(&native, &handle, nil), Int32(TAPIRSCAN_INVALID_ARGUMENT.rawValue))
        native.struct_size = UInt32(MemoryLayout<tapirscan_scanner_options>.size)
        XCTAssertEqual(tapirscan_scanner_create(&native, &handle, nil), Int32(TAPIRSCAN_OK.rawValue))
        XCTAssertEqual(tapirscan_scanner_destroy(handle), Int32(TAPIRSCAN_OK.rawValue))
    }

    func testInspectionReportsTheSameBarcodesAndMetadata() throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner(options: ScannerOptions(mode: .high))
        let inspection = try scanner.inspect(pixels, width: width, height: height, channels: 1)
        XCTAssertEqual(
            inspection.barcodes,
            try scanner.scan(pixels, width: width, height: height, channels: 1).barcodes)
        XCTAssertEqual(inspection.values, [text])
        XCTAssertEqual(inspection.best?.text, text)
        XCTAssertEqual(inspection.width, width)
        XCTAssertEqual(inspection.height, height)
        XCTAssertEqual(inspection.mode, .high)
        XCTAssertTrue(inspection.elapsedMs >= 0)
        XCTAssertTrue(inspection.diagnostics.hasPrefix("{"))
    }

    func testErrorsCarryTheStatusAndNamedCode() throws {
        let scanner = try BarcodeScanner()
        XCTAssertThrowsError(try scanner.scan([0, 0], width: 3, height: 3, channels: 1)) { error in
            let failure = error as? TapirscanError
            XCTAssertFalse(failure?.message.isEmpty ?? true)
            XCTAssertEqual(failure?.status, Int32(TAPIRSCAN_INVALID_ARGUMENT.rawValue))
            XCTAssertEqual(failure?.code, .invalidInput)
        }
        // Out-of-range sizes reach the library as errors instead of trapping.
        XCTAssertThrowsError(try scanner.scan([0, 0], width: 3, height: 3, channels: Int.max))
        XCTAssertThrowsError(try scanner.scan([0, 0], width: -3, height: 3, channels: 1))
        XCTAssertThrowsError(try BarcodeScanner(options: ScannerOptions(formats: []))) {
            XCTAssertEqual(($0 as? TapirscanError)?.code, .invalidInput)
        }
        XCTAssertEqual(TapirscanError(status: Int32(TAPIRSCAN_INVALID_HANDLE.rawValue)).code, .disposed)
        XCTAssertEqual(TapirscanError(status: Int32(TAPIRSCAN_INTERNAL_ERROR.rawValue)).code, .engine)
    }

    func testGeneratedFormatsMatchTheCHeader() {
        XCTAssertEqual(Formats.retail.rawValue, TAPIRSCAN_FORMATS_RETAIL)
        XCTAssertEqual(Formats.common1D.rawValue, TAPIRSCAN_FORMATS_COMMON_1D)
        XCTAssertEqual(Formats.common.rawValue, TAPIRSCAN_FORMATS_COMMON)
        XCTAssertEqual(Formats.linear.rawValue, TAPIRSCAN_FORMATS_LINEAR)
        XCTAssertEqual(Formats.matrix.rawValue, TAPIRSCAN_FORMATS_MATRIX)
        XCTAssertEqual(Formats.gs1.rawValue, TAPIRSCAN_FORMATS_GS1)
        XCTAssertEqual(Formats.all.rawValue, TAPIRSCAN_FORMATS_ALL)
        for format in Format.allCases {
            XCTAssertEqual(format.name, String(cString: tapirscan_format_name(format.rawValue)))
        }
    }

    func testRGBAConversionChecksDimensionsBeforeAllocating() throws {
        // Check conversion sizes without allocating the corresponding image buffers.
        XCTAssertEqual(try rgbaByteCount(width: 3, height: 3), 36)
        XCTAssertEqual(try rgbaByteCount(width: 16_384, height: 16_384), 1024 * 1024 * 1024)
        XCTAssertEqual(try rgbaByteCount(width: 65_535, height: 3), 65_535 * 3 * 4)
        for (width, height) in [(2, 3), (3, 2), (-3, 3), (65_536, 3), (3, 65_536),
                                (16_385, 16_384), (Int.max, Int.max)] {
            XCTAssertThrowsError(try rgbaByteCount(width: width, height: height)) {
                XCTAssertEqual(($0 as? TapirscanError)?.code, .invalidInput)
            }
        }
    }

    func testScansCGImages() throws {
        let (pixels, width, height) = ean13(text)
        let provider = CGDataProvider(data: Data(pixels) as CFData)!
        let image = CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 8,
            bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
            provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
        )!
        let scanner = try BarcodeScanner()
        XCTAssertEqual(try scanner.scan(image).values, [text])
        XCTAssertEqual(try scanner.inspect(image).values, [text])
    }

    func testScansCameraPixelBuffers() throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner()
        for format in [kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_32BGRA] {
            var buffer: CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil, width, height, format, nil, &buffer), kCVReturnSuccess)
            let frame = buffer!
            CVPixelBufferLockBaseAddress(frame, [])
            if format == kCVPixelFormatType_32BGRA {
                let stride = CVPixelBufferGetBytesPerRow(frame)
                let base = CVPixelBufferGetBaseAddress(frame)!.assumingMemoryBound(to: UInt8.self)
                for y in 0..<height {
                    for x in 0..<width {
                        let v = pixels[y * width + x], p = base + y * stride + x * 4
                        (p[0], p[1], p[2], p[3]) = (v, v, v, 255)
                    }
                }
            } else {
                let stride = CVPixelBufferGetBytesPerRowOfPlane(frame, 0)
                let base = CVPixelBufferGetBaseAddressOfPlane(frame, 0)!.assumingMemoryBound(to: UInt8.self)
                for y in 0..<height {
                    for x in 0..<width { base[y * stride + x] = pixels[y * width + x] }
                }
            }
            CVPixelBufferUnlockBaseAddress(frame, [])
            XCTAssertEqual(try scanner.scan(frame).values, [text], "format \(format)")
            XCTAssertEqual(try scanner.inspect(frame).values, [text], "format \(format)")
        }
    }

    @MainActor
    func testAsyncOverloadsScanFromTheMainActor() async throws {
        let (pixels, width, height) = ean13(text)
        let scanner = try BarcodeScanner()
        let result = try await scanner.scan(pixels, width: width, height: height, channels: 1)
        XCTAssertEqual(result.values, [text])
        let inspection = try await scanner.inspect(pixels, width: width, height: height, channels: 1)
        XCTAssertEqual(inspection.values, [text])
        let provider = CGDataProvider(data: Data(pixels) as CFData)!
        let image = CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 8,
            bytesPerRow: width, space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.none.rawValue),
            provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
        )!
        async let first = scanner.scan(image)
        async let second = scanner.scan(image)
        let both = try await [first, second]
        XCTAssertEqual(both.map(\.values), [[text], [text]])
        do {
            _ = try await scanner.scan([UInt8](repeating: 0, count: 4), width: 2, height: 2, channels: 1)
            XCTFail("expected invalid input")
        } catch let error as TapirscanError {
            XCTAssertEqual(error.code, .invalidInput)
        }
    }

    func testParsesContent() throws {
        let wifi = try XCTUnwrap(try parseContent("WIFI:S:Café;T:WPA;P:secret;;"))
        XCTAssertEqual(wifi.kind, .wifi)
        XCTAssertEqual(wifi.kind.name, "WiFi")
        XCTAssertEqual(wifi["ssid"], "Café")
        XCTAssertNil(wifi["hidden"])
        XCTAssertEqual(try parseContent("0109506000134352", gs1: true)?.all("01"), ["09506000134352"])
        XCTAssertNil(try parseContent("0109506000134352"))
        let barcode = Barcode(
            text: "geo:47.37,8.54", format: .qrCode, polygon: [], support: 1, payloadBytes: nil,
            eanAddOn: nil, gs1: false, readerInitialization: false, structuredAppend: nil,
            codabarStartStop: nil, composite: nil, symbologyIdentifier: nil)
        XCTAssertEqual(try barcode.content?.kind, .geo)
        XCTAssertEqual(try parseContent(barcode)?["latitude"], "47.37")
        let leitcode = Barcode(
            text: "21348075012255", format: .itf, polygon: [], support: 1, payloadBytes: nil,
            eanAddOn: nil, gs1: false, readerInitialization: false, structuredAppend: nil,
            codabarStartStop: nil, composite: nil, symbologyIdentifier: nil)
        XCTAssertNil(try parseContent(leitcode.text))
        XCTAssertEqual(try parseContent(leitcode)?.kind, .leitcode)
        XCTAssertEqual(try parseContent(leitcode)?["postalCode"], "21348")
    }

    func testRectStartsInsideTheImage() {
        let barcode = Barcode(
            text: "", format: .qrCode,
            polygon: [Point(x: -3.5, y: -2), Point(x: 6.5, y: -2), Point(x: 6.5, y: 4), Point(x: -3.5, y: 4)],
            support: 1, payloadBytes: nil, eanAddOn: nil, gs1: false, readerInitialization: false,
            structuredAppend: nil, codabarStartStop: nil, composite: nil, symbologyIdentifier: nil)
        XCTAssertEqual(barcode.rect, Rect(left: 0, top: 0, width: 7, height: 4))
    }

    func testNativeStructLayouts() {
        XCTAssertEqual(MemoryLayout<tapirscan_scanner_options>.size, 24)
        XCTAssertEqual(MemoryLayout<tapirscan_image>.size, 48)
        XCTAssertEqual(MemoryLayout<tapirscan_image>.offset(of: \.data), 40)
        XCTAssertEqual(MemoryLayout<tapirscan_scan_options>.size, 24)
        XCTAssertEqual(MemoryLayout<tapirscan_summary>.size, 48)
        XCTAssertEqual(MemoryLayout<tapirscan_barcode>.size, 160)
        XCTAssertEqual(MemoryLayout<tapirscan_barcode>.offset(of: \.composite_linear_length), 152)
        XCTAssertEqual(MemoryLayout<tapirscan_region>.size, 80)
        XCTAssertEqual(MemoryLayout<tapirscan_content_summary>.size, 16)
        XCTAssertEqual(MemoryLayout<tapirscan_content_lengths>.size, 24)
    }

    func testContentKindNamesMatchTheNativeLibrary() {
        for kind in ContentKind.allCases {
            XCTAssertEqual(kind.name, String(cString: tapirscan_content_kind_name(kind.rawValue)))
        }
        XCTAssertNil(tapirscan_content_kind_name(0))
        XCTAssertNil(tapirscan_content_kind_name(UInt32(ContentKind.allCases.count + 1)))
    }
}
