"""Static consumer contract, including expected errors checked by mypy strict."""

from collections.abc import Iterator
from pathlib import Path
from tempfile import NamedTemporaryFile, SpooledTemporaryFile
from zipfile import ZipFile

import numpy as np
import PIL.Image
import tapirscan
from tapirscan import (
    Barcode,
    BarcodeFormat,
    InspectionResult,
    PixelImage,
    ScanResult,
)
from tapirscan.write import (
    Logo,
    VerifyResult,
    WrittenImage,
    svg,
    verify,
)
from tapirscan.write.scenes import (
    Code,
    CodeTruth,
    RandomCode,
    RandomScene,
    random_scene,
)
from typing_extensions import assert_type


def inputs() -> None:
    """Every kind of image is accepted, and what is no image is not."""
    tapirscan.scan("label.png")
    tapirscan.scan(Path("label.png"))
    tapirscan.scan(b"data of a file")
    with Path("label.png").open("rb") as file:
        tapirscan.scan(file)
    with ZipFile("labels.zip") as labels, labels.open("a.png") as member:
        tapirscan.scan(member)
    with NamedTemporaryFile() as temporary, SpooledTemporaryFile() as spooled:
        tapirscan.scan(temporary)
        tapirscan.scan(spooled)
    tapirscan.scan(PIL.Image.new("L", (9, 9)))
    tapirscan.scan(np.zeros((9, 9), np.uint16), value_range=(0, 4095))
    tapirscan.scan(memoryview(bytes(81)).cast("B", (9, 9)))
    tapirscan.scan(PixelImage(bytes(81), width=9, height=9))
    tapirscan.scan(WrittenImage(1, 1, 4, bytes(4)))
    tapirscan.scan(None)  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    with Path("label.txt").open() as text:
        tapirscan.scan(text)  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    tapirscan.scan(object())  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]


def options(scanner: tapirscan.Scanner, image: PixelImage) -> None:
    """Mix names, members and groups; misspelled options are errors."""
    qr = BarcodeFormat.QR_CODE
    scanner.scan(image, formats=qr)
    scanner.scan(image, formats="1D")
    scanner.scan(image, formats=[qr, "EAN13", "retail"])
    scanner.scan(image, formats=(qr, "EAN13"))
    chosen = [BarcodeFormat.EAN13]
    scanner.scan(image, formats=chosen)
    tapirscan.Scanner(formats={"QRCode"})
    tapirscan.Scanner(formats=tapirscan.FORMAT_GROUPS["2D"])
    assert_type(scanner.mode, tapirscan.Mode)
    assert_type(scanner.formats, tuple[BarcodeFormat, ...])
    assert_type(scanner.ean_add_on_policy, tapirscan.EanAddOnPolicy)
    assert_type(scanner.parallel, bool)
    tapirscan.scan(image, mode="typo")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    tapirscan.scan(image, formats="QR")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]
    tapirscan.scan(image, layout="CHW")  # type: ignore[call-arg]  # ty: ignore[unknown-argument]


def results(scanner: tapirscan.Scanner, image: PixelImage, several: bool) -> None:  # noqa: FBT001
    """Types of results."""
    result = tapirscan.scan(image)
    assert_type(result, ScanResult)
    assert_type(scanner.scan(image), ScanResult)
    assert_type(tapirscan.scan_first(image), Barcode | None)
    assert_type(scanner.scan_first(image), Barcode | None)
    assert_type(tapirscan.scan_many([image]), Iterator[tuple[PixelImage, ScanResult]])
    mixed: list[str | PixelImage] = ["a.png", image]
    assert_type(
        tapirscan.scan_many(mixed, return_exceptions=several),
        Iterator[tuple[str | PixelImage, ScanResult | Exception]],
    )
    assert_type(result.values, list[str])
    assert_type(result.image_size.width, int)
    assert_type(result[0], Barcode)
    assert_type(result[1:], tuple[Barcode, ...])
    for read in result:
        assert_type(read, Barcode)
        assert_type(read.text, str)
        assert_type(read.support, int)
        assert_type(read.format, BarcodeFormat)
        _ = read.format == "QRCode"
        assert_type(read.rect.box, tuple[int, int, int, int])
        assert_type(read.center, tapirscan.Point)
        assert_type(read.payload_bytes, bytes | None)
        assert_type(read.gs1, bool)
        assert_type(read.symbology_identifier, str | None)
        assert_type(read.structured_append, tapirscan.StructuredAppend | None)
        if read.content is not None:
            assert_type(read.content["ssid"], str)
            assert_type(read.content.get("ssid"), str | None)
            assert_type(read.content.get_all("ssid"), list[str])
            assert_type(read.content.fields, tuple[tuple[str, str], ...])
        read.text = "overwrite"  # type: ignore[misc]  # ty: ignore[invalid-assignment]
    inspection = scanner.inspect(image, color_order="BGR")
    assert_type(inspection, InspectionResult)
    assert_type(inspection.elapsed_ms, float)
    for region in inspection.undecoded:
        assert_type(region.format, BarcodeFormat | None)
        assert_type(region.polygon[0], tapirscan.Point)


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
    Code("QRCode", "x", (320, 240))  # type: ignore[call-arg]  # ty: ignore[too-many-positional-arguments]
    Code("QRCode", "x", random=1)  # type: ignore[call-arg]  # ty: ignore[unknown-argument]
    Code("QRCode", "x", occlude=1)  # type: ignore[call-arg]  # ty: ignore[unknown-argument]
    assert_type(truth.outline, tuple[tuple[float, float], ...])
    assert_type(truth.covered, float)


def style_consumer() -> None:
    """Styled QR options and verify."""
    svg(BarcodeFormat.QR_CODE, "x")
    verify(BarcodeFormat.QR_CODE, "x")
    Code(BarcodeFormat.EAN13, "x")
    logo = Logo("logo.png", size=0.2, round=True)
    assert_type(
        svg("QRCode", "x", module_shape="dots", eye_shape="circle", logo=logo), str
    )
    svg(
        "QRCode",
        "x",
        eye_color="cc0000",
        logo=WrittenImage(1, 1, 4, bytes(4)),
    )
    assert_type(verify("QRCode", "x", module_shape="rounded", logo=logo), VerifyResult)
    assert_type(verify("QRCode", "x").failures[0]["module_size"], float)
    Logo("logo.png", 0.2)  # type: ignore[call-arg]  # ty: ignore[too-many-positional-arguments]
    svg("QRCode", "x", module_shape="hexagon")  # type: ignore[arg-type]  # ty: ignore[invalid-argument-type]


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
