"""What can be scanned. Pillow, NumPy and PyTorch are never imported for the types."""

from __future__ import annotations

import os
from dataclasses import dataclass, field
from typing import Any, Protocol, TypeAlias


class ImageError(ValueError):
    """The image can't be scanned.

    Its file type is unknown, or it is damaged, empty, too large, or has values outside
    the expected range.
    """

    __module__ = "tapirscan"  # What a traceback shows.


@dataclass(frozen=True, slots=True, kw_only=True)
class PixelImage:
    """Raw 8-bit pixels, for cameras and decoders without an array type.

    Example:
        >>> PixelImage(bytes(640 * 480), width=640, height=480)
        PixelImage(width=640, height=480, channels=1, stride=None)

    """

    data: bytes | bytearray | memoryview = field(repr=False, kw_only=False)
    """The pixels, row by row; not an encoded file such as a PNG."""
    width: int
    """Width in pixels."""
    height: int
    """Height in pixels."""
    channels: int = 1
    """1 (gray), 3 (RGB) or 4 (RGBA, whose alpha is ignored)."""
    stride: int | None = None
    """Bytes from one row to the next; None means `width * channels`."""


class SupportsRead(Protocol):
    """A file that is open for reading bytes."""

    def read(self) -> bytes:
        """Return the bytes up to the end."""


class SupportsArray(Protocol):
    """An array: NumPy's, a Pillow image, or that of another library."""

    @property
    def __array_interface__(self) -> dict[str, Any]:
        """NumPy's description of the pixels."""


class SupportsTensor(Protocol):
    """A PyTorch tensor."""

    def detach(self) -> Any:  # noqa: ANN401
        """Return the values without their history."""

    def cpu(self) -> Any:  # noqa: ANN401
        """Return the values in main memory."""


ImageInput: TypeAlias = (
    str
    | os.PathLike[str]
    | bytes
    | bytearray
    | memoryview
    | SupportsRead
    | SupportsArray
    | SupportsTensor
    | PixelImage
)
"""A path, the bytes of an image file, an open binary file, a Pillow image, an array, a
tensor or raw pixels."""
