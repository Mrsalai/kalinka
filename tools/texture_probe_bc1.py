#!/usr/bin/env python3
"""Convert an opt-in captured BC1 mip to PNG for local visual identification."""

import argparse
import struct
import zlib
from pathlib import Path


def rgba565(v):
    r, g, b = (v >> 11) & 31, (v >> 5) & 63, v & 31
    return ((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2), 255)


def decode(data, width, height):
    bw, bh = (width + 3) // 4, (height + 3) // 4
    if width <= 0 or height <= 0 or len(data) != bw * bh * 8:
        raise ValueError("BC1 data size does not match the mip dimensions")
    image = bytearray(width * height * 4)
    for by in range(bh):
        for bx in range(bw):
            c0, c1, bits = struct.unpack_from("<HHI", data, (by * bw + bx) * 8)
            a, b = rgba565(c0), rgba565(c1)
            if c0 > c1:
                c = tuple((2 * a[i] + b[i]) // 3 for i in range(3)) + (255,)
                d = tuple((a[i] + 2 * b[i]) // 3 for i in range(3)) + (255,)
            else:
                c = tuple((a[i] + b[i]) // 2 for i in range(3)) + (255,)
                d = (0, 0, 0, 0)
            colors = (a, b, c, d)
            for py in range(4):
                for px in range(4):
                    x, y = bx * 4 + px, by * 4 + py
                    if x < width and y < height:
                        off = (y * width + x) * 4
                        image[off:off + 4] = bytes(colors[(bits >> (2 * (py * 4 + px))) & 3])
    return image


def chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xffffffff)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--width", type=int, required=True, help="full-resolution texture width")
    parser.add_argument("--height", type=int, required=True, help="full-resolution texture height")
    parser.add_argument("--mip", type=int, required=True, help="title mip level in the capture filename")
    args = parser.parse_args()
    if not (1 <= args.width <= 16384 and 1 <= args.height <= 16384 and 0 <= args.mip <= 31):
        parser.error("dimensions or mip outside supported range")
    w, h = max(1, args.width >> args.mip), max(1, args.height >> args.mip)
    pixels = decode(args.source.read_bytes(), w, h)
    rows = b"".join(b"\0" + pixels[y * w * 4:(y + 1) * w * 4] for y in range(h))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))
    args.output.write_bytes(png)
    print(f"{args.output}: {w}x{h}")


if __name__ == "__main__":
    main()
