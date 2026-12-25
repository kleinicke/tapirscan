"""Install a wheel in an isolated environment and decode with the bundled library."""

import argparse
import json
import os
import subprocess
import tempfile
import venv
import zipfile
from pathlib import Path

from fixture_data import TEXT, fixtures

SMOKE = """
import importlib.util, json, pathlib, sys
import tapirscan
assert importlib.util.find_spec("tapirscan.pyzbar") is None
pixels = pathlib.Path(sys.argv[1]).read_bytes()
for mode in ('low', 'medium', 'high'):
    with tapirscan.Scanner(mode) as scanner:
        result = scanner.scan(
            tapirscan.PixelImage(pixels, width=480, height=180)
        )
        if result.values != [sys.argv[2]]:
            raise AssertionError((mode, result))
from tapirscan.write import image
written = image('QRCode', 'tapirscan.write', module_size=3)
written.save('code.png')
result = tapirscan.scan('code.png')
if result.values != ['tapirscan.write']:
    raise AssertionError(('write', result))
print(json.dumps({
    'package': tapirscan.__file__, 'modes': 3, 'bundled': True, 'write': True
}))
"""

WRITERS = {"libtapirscan_write.so", "libtapirscan_write.dylib", "tapirscan_write.dll"}


def main() -> None:
    """Reject pure wheels and run the package as a user would install it."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("wheel", type=Path)
    parser.add_argument("--fixtures", type=Path)
    args = parser.parse_args()
    wheel = args.wheel.resolve()
    with zipfile.ZipFile(wheel) as archive:
        native = [
            entry.filename
            for entry in archive.infolist()
            if "/_native/" in entry.filename and not entry.is_dir()
        ]
        writers = [name for name in native if Path(name).name in WRITERS]
        if len(writers) != 1 or len(native) != len(writers) + 1:
            msg = f"Expected the native library and the writer, found {native}"
            raise RuntimeError(msg)
        metadata = next(n for n in archive.namelist() if n.endswith(".dist-info/WHEEL"))
        if b"Root-Is-Purelib: false" not in archive.read(metadata):
            msg = "Native wheels must not be labelled pure Python"
            raise RuntimeError(msg)
    with tempfile.TemporaryDirectory(prefix="tapirscan-wheel-") as temporary:
        root = Path(temporary)
        venv.EnvBuilder(with_pip=True).create(root / "venv")
        python = (
            root / "venv" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        )
        # The tests need typing_extensions, the package doesn't.
        subprocess.run(
            [str(python), "-m", "pip", "install", str(wheel), "typing_extensions"],
            check=True,
        )
        image = root / "barcode.raw"
        image.write_bytes(next(fixtures())[1])
        env = os.environ.copy()
        env.pop("PYTHONPATH", None)
        output = subprocess.check_output(
            [str(python), "-I", "-c", SMOKE, str(image), TEXT],
            cwd=root,
            env=env,
            text=True,
        )
        result = json.loads(output)
        if (
            not Path(result["package"])
            .resolve()
            .is_relative_to((root / "venv").resolve())
        ):
            msg = "Smoke test imported outside the isolated environment"
            raise RuntimeError(msg)
        print(output.strip())
        command = root / "venv" / ("Scripts" if os.name == "nt" else "bin")
        line = subprocess.check_output(
            [str(command / "tapirscan"), "code.png"], cwd=root, env=env, text=True
        )
        if line != "QRCode\ttapirscan.write\n":
            msg = f"The command tapirscan printed {line!r}"
            raise RuntimeError(msg)
        package = str(Path(result["package"]).parent.parent)
        subprocess.run(
            [str(python), str(Path(__file__).with_name("test_python_scan.py"))],
            cwd=root,
            env={**env, "BARCODE_PYTHON_PACKAGE": package},
            check=True,
        )
        if args.fixtures:
            consumer = root / "consumer.py"
            consumer.write_bytes(
                (Path(__file__).parent / "test_api_consumer.py").read_bytes()
            )
            subprocess.run(
                [str(python), "-I", str(consumer), str(args.fixtures.resolve())],
                cwd=root,
                env=env,
                check=True,
            )


if __name__ == "__main__":
    main()
