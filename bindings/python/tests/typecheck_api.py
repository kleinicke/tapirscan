"""Static consumer contract, including expected errors checked by mypy strict."""

import tapirscan as barcode
from tapirscan import Barcode, ImageInput, InspectionResult, PixelImage, ScanResult
from tapirscan.write import (
    Code,
    CodeTruth,
    Logo,
    RandomCode,
    RandomScene,
    VerifyResult,
    WrittenImage,
    random_scene,
    svg,
    verify,
)
from typing_extensions import assert_type


def consumer(image: ImageInput, scanner: barcode.Scanner) -> None:
    """Verify accepted API types and intentional static error cases."""
    assert_type(scanner.scan(image), ScanResult)
    assert_type(barcode.scan(image), ScanResult)
    assert_type(barcode.scan_many([image, image], workers=2), list[ScanResult])
    result = barcode.inspect(image, ean_add_on_policy="read")
    assert_type(scanner.ean_add_on_policy, barcode.EanAddOnPolicy)
    assert_type(scanner.parallel, bool | None)
    assert_type(result, InspectionResult)
    assert_type(result.values, list[str])
    assert_type(result.best, Barcode | None)
    assert_type(result.undecoded, tuple[barcode.UndecodedRegion, ...])
    assert_type(scanner.inspect(image, color_order="BGR"), InspectionResult)
    assert_type(result.barcodes[0].payload_bytes, bytes | None)
    result.as_dict()
    raw = PixelImage(bytes(30), width=5, height=6)
    assert_type(scanner.inspect(raw, formats="1D"), InspectionResult)
    qr = barcode.BarcodeFormat.QR_CODE
    scanner.scan(raw, formats=qr)
    scanner.scan(raw, formats=[qr, barcode.BarcodeFormat.EAN13])
    scanner.scan(raw, formats=[qr, "EAN13"])
    scanner.scan(raw, formats=(qr, "EAN13"))
    scanner.scan(raw, formats=[*barcode.gs1_formats, "Aztec"])
    scanner.scan(raw, formats="gs1")
    chosen = [barcode.BarcodeFormat.EAN13]
    scanner.scan(raw, formats=chosen)
    barcode.Scanner(formats=chosen)
    for read in result.barcodes:
        assert_type(read.text, str)
        assert_type(read.support, int)
        assert_type(read.format, barcode.BarcodeFormat)
        _ = read.format == barcode.BarcodeFormat.QR_CODE
        _ = read.format == "QRCode"
        assert_type(read.gs1, bool | None)
        assert_type(read.symbology_identifier, str | None)
        assert_type(read.structured_append, barcode.StructuredAppend | None)
        assert_type(read.content, barcode.Content | None)
        if read.content is not None:
            assert_type(read.content.get("ssid"), str | None)
    if result.diagnostics.regions is not None:
        for region in result.diagnostics.regions.undecoded:
            assert_type(region, barcode.UndecodedRegion)
            assert_type(region.polygon[0], barcode.Point)
            region.text = "decoded"  # type: ignore[attr-defined]  # ty: ignore[invalid-assignment]
        for candidate in result.diagnostics.regions.candidates:
            assert_type(candidate.unfinished, bool)
            assert_type(candidate.polygon[0].x, float)
    barcode.inspect(image, mode="typo")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    barcode.inspect(image, debug="yes")  # type: ignore[call-arg]  # ty: ignore[unknown-argument]
    barcode.inspect(object())  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    result[0]  # type: ignore[index]  # ty: ignore[not-subscriptable]
    result.barcodes[0].text = "overwrite"  # type: ignore[misc]  # ty: ignore[invalid-assignment]


def scene_consumer(truth: CodeTruth) -> None:
    """Scene option names and ground truth types."""
    Code(
        "QRCode",
        "x",
        occluders=[{"kind": "finger", "at": (0.5, 0.5), "size": 2}],
        specular={"strength": 0.3, "position": 0.0, "width": 0.3},
        bottle={"color": "285a32", "cap": "ffffff"},
        grain=0.2,
        rough_edges=0.2,
        fade=0.2,
    )
    RandomCode(
        "QRCode",
        "x",
        tilt=("auto", (-10, 10)),
        curve=(0, 30),
        occluders=2,
        specular={"strength": 0.5},
        bottle="285a32",
        occluder_kind="tape",
        random=0.7,
    )
    drawn = random_scene(300, 200, [RandomCode("QRCode", "x")], seed=2**64 - 1)
    assert_type(drawn, RandomScene)
    assert_type(drawn.render().codes, tuple[CodeTruth, ...])
    Code("QRCode", "x", random=1)  # type: ignore[call-arg]  # ty: ignore[unknown-argument]
    Code("QRCode", "x", occlude=1)  # type: ignore[call-arg]  # ty: ignore[unknown-argument]
    assert_type(truth.outline, tuple[tuple[float, float], ...])
    assert_type(truth.covered, float)


def style_consumer() -> None:
    """Styled QR options and verify."""
    svg(barcode.BarcodeFormat.QR_CODE, "x")
    verify(barcode.BarcodeFormat.QR_CODE, "x")
    Code(barcode.BarcodeFormat.EAN13, "x")
    logo = Logo(2, 2, bytes(16), size=0.2, round=True)
    assert_type(
        svg("QRCode", "x", module_shape="dots", eye_shape="circle", logo=logo), str
    )
    svg(
        "QRCode",
        "x",
        eye_color="cc0000",
        logo={"width": 2, "height": 2, "data": bytes(16)},
    )
    assert_type(verify("QRCode", "x", module_shape="rounded", logo=logo), VerifyResult)
    assert_type(verify("QRCode", "x").failures[0]["module_size"], float)
    assert_type(Logo.from_image(WrittenImage(1, 1, 4, bytes(4))), Logo)
    svg("QRCode", "x", module_shape="hexagon")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    verify("QRCode", "x", module_size=3)  # type: ignore[call-arg]


def payload_consumer() -> None:
    """Payload builders return text; wrong fields and types are static errors."""
    from tapirscan.write import payload  # noqa: PLC0415

    assert_type(payload.wifi(ssid="Cafe", password="correct horse"), str)  # noqa: S106
    assert_type(
        payload.swiss_qr(
            iban="CH4431999123000889012",
            currency="CHF",
            creditor={"name": "A", "country": "CH"},
        ),
        str,
    )
    assert_type(svg("QRCode", "x", variant="SwissQR", swiss_cross=True), str)
    payload.wifi(ssid="x", security="WPA3")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    payload.geo(latitude=1)  # type: ignore[call-arg]  # ty: ignore[missing-argument]
