"""Packs rendered PNGs into macOS .icns and Windows .ico containers.

Usage: icon-containers.py <png-dir> <out.icns> <out.ico>

<png-dir> holds misketch-<size>.png for 16, 32, 48, 64, 128, 256, 512 and 1024.
Both formats store the PNGs unchanged, which current macOS and Windows read.
"""

import struct
import sys
from pathlib import Path

# icns element types and the PNG size each holds (the @2x types reuse a larger PNG).
ICNS_TYPES = [
    (b"icp4", 16), (b"icp5", 32), (b"ic11", 32), (b"ic12", 64),
    (b"ic07", 128), (b"ic13", 256), (b"ic08", 256), (b"ic14", 512),
    (b"ic09", 512), (b"ic10", 1024),
]
ICO_SIZES = [16, 32, 48, 64, 128, 256]


def write_icns(pngs, out):
    elements = b"".join(kind + struct.pack(">I", 8 + len(pngs[size])) + pngs[size] for kind, size in ICNS_TYPES)
    out.write_bytes(b"icns" + struct.pack(">I", 8 + len(elements)) + elements)


def write_ico(pngs, out):
    header = struct.pack("<HHH", 0, 1, len(ICO_SIZES))
    offset = len(header) + 16 * len(ICO_SIZES)
    directory, images = b"", b""
    for size in ICO_SIZES:
        data = pngs[size]
        # A width or height of 0 means 256.
        directory += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset + len(images))
        images += data
    out.write_bytes(header + directory + images)


def main():
    png_dir, icns, ico = (Path(arg) for arg in sys.argv[1:4])
    sizes = {size for _, size in ICNS_TYPES} | set(ICO_SIZES)
    pngs = {size: (png_dir / f"misketch-{size}.png").read_bytes() for size in sizes}
    write_icns(pngs, icns)
    write_ico(pngs, ico)


if __name__ == "__main__":
    main()
