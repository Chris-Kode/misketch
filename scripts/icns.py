"""Packs rendered PNGs into a macOS .icns file.

Usage: icns.py <png-dir> <out.icns>

<png-dir> holds misketch-<size>.png for 16, 32, 64, 128, 256, 512 and 1024.
The PNGs are stored unchanged, which current macOS reads.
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


def main():
    png_dir, out = Path(sys.argv[1]), Path(sys.argv[2])
    elements = b""
    for kind, size in ICNS_TYPES:
        png = (png_dir / f"misketch-{size}.png").read_bytes()
        elements += kind + struct.pack(">I", 8 + len(png)) + png
    out.write_bytes(b"icns" + struct.pack(">I", 8 + len(elements)) + elements)


if __name__ == "__main__":
    main()
