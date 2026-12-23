"""Exercise research rejection."""

import tempfile
import unittest
from pathlib import Path

from check_repository_boundary import violations


class Boundary(unittest.TestCase):
    """Test actual filesystem additions, independent of the Git index."""

    def test_production_files_are_allowed(self) -> None:
        """Maintained documents and recovery code pass."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in (
                "docs/DEVELOPMENT.md",
                "multiformat/src/sampling.rs",
                "bindings/rust/src/pipeline.rs",
            ):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            self.assertEqual(violations(root), [])

    def test_archive_and_report_are_rejected(self) -> None:
        """Untracked research files cannot enter a normal verified build."""
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in (
                "historical/multiformat/src/lib.rs",
                "docs/RECOVERY_20260928.md",
            ):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            self.assertEqual(
                violations(root),
                ["docs/RECOVERY_20260928.md", "historical"],
            )


if __name__ == "__main__":
    unittest.main()
