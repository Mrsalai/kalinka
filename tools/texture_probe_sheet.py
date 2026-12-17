#!/usr/bin/env python3
"""Make labeled contact sheets from opt-in BC1 scan files (requires Pillow)."""

import argparse
import re
from pathlib import Path
from PIL import Image, ImageDraw


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("directory", type=Path)
    p.add_argument("output", type=Path)
    args = p.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    captures = sorted(args.directory.glob("*.bc1"))
    count = 0
    sheet = None
    for path in captures:
        match = re.fullmatch(r"([0-9a-f]{8})_(\d+)_(\d+)x(\d+)_mip(\d+)\.bc1", path.name)
        if not match:
            continue
        file_hash, index, width, height, mip = match.groups()
        width, height, mip = int(width), int(height), int(mip)
        w, h = max(1, width >> mip), max(1, height >> mip)
        try:
            raw = path.read_bytes()
            if len(raw) != ((w + 3) // 4) * ((h + 3) // 4) * 8:
                continue
            pic = Image.frombytes("RGBA", (w, h), raw, "bcn", 1)
        except (ValueError, OSError):
            continue
        if count % 64 == 0:
            sheet = Image.new("RGB", (8 * 192, 8 * 160), "#303030")
        pic.thumbnail((184, 128))
        x, y = (count % 8) * 192, ((count % 64) // 8) * 160
        sheet.paste(pic, (x + 4 + (184 - pic.width) // 2, y), pic)
        ImageDraw.Draw(sheet).text((x + 4, y + 129), f"{file_hash}:{index}\n{width}x{height} mip{mip}", fill="white")
        count += 1
        if count % 64 == 0:
            sheet.save(args.output / f"sheet-{count // 64 - 1:02}.png")
    if sheet is not None and count % 64:
        sheet.save(args.output / f"sheet-{count // 64:02}.png")
    print(f"Saved {count} candidate thumbnails to {args.output}")


if __name__ == "__main__":
    main()
