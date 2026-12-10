import 'dart:ffi';

import 'package:tapirscan/src/bindings.g.dart';
import 'package:test/test.dart';

void main() {
  test('native struct layouts match C ABI 8', () {
    expect(sizeOf<tapirscan_scanner_options>(), 24);
    // The trailing data pointer makes the image 44 bytes on 32-bit x86.
    expect(sizeOf<tapirscan_image>(), anyOf(48, 44));
    expect(sizeOf<tapirscan_scan_options>(), 24);
    expect(sizeOf<tapirscan_summary>(), 48);
    expect(sizeOf<tapirscan_barcode>(), 160);
    expect(sizeOf<tapirscan_region>(), 80);
    expect(sizeOf<tapirscan_content_summary>(), 16);
    expect(sizeOf<tapirscan_content_lengths>(), 24);
  });
}
