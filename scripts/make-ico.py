#!/usr/bin/env python3
"""Writes assets/refdesk.ico from assets/refdesk.svg (the Windows icon, WP-103).

    scripts/make-ico.py

Each size is drawn from the SVG at that size by GdkPixbuf's SVG loader (librsvg), not scaled
from one large picture, and stored as PNG in the icon file (Windows Vista and later read PNG
icon entries). Needs the GdkPixbuf bindings for Python (`gir1.2-gdkpixbuf-2.0`, `python3-gi`)
and the SVG pixbuf loader (`librsvg2-common`), all on a stock Ubuntu desktop.
"""

import struct
import sys
from pathlib import Path

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf  # noqa: E402

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]


def render_png(svg: Path, size: int) -> bytes:
    pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_size(str(svg), size, size)
    if (pixbuf.get_width(), pixbuf.get_height()) != (size, size) or not pixbuf.get_has_alpha():
        raise SystemExit(f"make-ico.py: the {size}px picture came out wrong")
    ok, data = pixbuf.save_to_bufferv("png", [], [])
    if not ok:
        raise SystemExit(f"make-ico.py: could not encode the {size}px picture")
    return bytes(data)


def main() -> int:
    root = Path(__file__).resolve().parent.parent
    svg = root / "assets" / "refdesk.svg"
    images = [render_png(svg, size) for size in SIZES]

    # ICONDIR, then one ICONDIRENTRY per image (width and height 0 mean 256), then the images.
    header = struct.pack("<HHH", 0, 1, len(SIZES))
    offset = 6 + 16 * len(SIZES)
    entries = b""
    for size, data in zip(SIZES, images):
        side = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    out = root / "assets" / "refdesk.ico"
    out.write_bytes(header + entries + b"".join(images))
    print(f"wrote {out} ({', '.join(map(str, SIZES))} px)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
