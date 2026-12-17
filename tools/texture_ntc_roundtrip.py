#!/usr/bin/env python3
"""Slow BC1 -> NTC -> BC1 proof of concept used by the opt-in mip hook.

stdin and stdout are tightly packed BC1 blocks; diagnostics go to stderr.
Requires Pillow, NVIDIA's ntc-cli and a CUDA-capable NVIDIA GPU.
"""
import os
import hashlib
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image


def rgb565(p):
    return ((p[0] >> 3) << 11) | ((p[1] >> 2) << 5) | (p[2] >> 3)


def unpack(v):
    return ((v >> 11) * 255 // 31, ((v >> 5) & 63) * 255 // 63, (v & 31) * 255 // 31)


def encode_bc1(image):
    """Simple CPU BC1 encoder, including the one-bit transparency mode."""
    image = image.convert('RGBA')
    w, h = image.size
    pix = image.load()
    out = bytearray()
    for y in range(0, h, 4):
        for x in range(0, w, 4):
            block = [pix[min(x + dx, w - 1), min(y + dy, h - 1)] for dy in range(4) for dx in range(4)]
            opaque = [p for p in block if p[3] >= 128]
            if not opaque:
                out += struct.pack('<HHI', 0, 0, 0xffffffff)
                continue
            lo = rgb565(tuple(min(p[c] for p in opaque) for c in range(3)))
            hi = rgb565(tuple(max(p[c] for p in opaque) for c in range(3)))
            transparent = len(opaque) != 16
            if transparent:
                c0, c1 = min(lo, hi), max(lo, hi)
            else:
                c0, c1 = max(lo, hi), min(lo, hi)
                if c0 == c1:
                    if c0 < 65535: c0 += 1
                    else: c1 -= 1
            a, b = unpack(c0), unpack(c1)
            if transparent:
                palette = [a, b, tuple((a[i]+b[i])//2 for i in range(3))]
            else:
                palette = [a, b, tuple((2*a[i]+b[i])//3 for i in range(3)), tuple((a[i]+2*b[i])//3 for i in range(3))]
            indices = 0
            for i, p in enumerate(block):
                idx = 3 if transparent and p[3] < 128 else min(range(len(palette)), key=lambda j: sum((p[k]-palette[j][k])**2 for k in range(3)))
                indices |= idx << (2*i)
            out += struct.pack('<HHI', c0, c1, indices)
    return out


def main():
    width, height = int(sys.argv[1]), int(sys.argv[2])
    cli = Path(sys.argv[3]).resolve()
    data = sys.stdin.buffer.read()
    if len(data) != ((width + 3)//4) * ((height + 3)//4) * 8:
        raise ValueError('unexpected BC1 input length')
    image = Image.frombytes('RGBA', (width, height), data, 'bcn', 1)
    steps = os.environ.get('VODKA_NTC_STEPS', '100')
    bpp = os.environ.get('VODKA_NTC_BPP', '2')
    cache = Path(os.environ.get('VODKA_NTC_CACHE_DIR', Path(os.environ.get('LOCALAPPDATA', tempfile.gettempdir())) / 'Vodka' / 'ntc-cache'))
    cache.mkdir(parents=True, exist_ok=True)
    cli_stat = cli.stat()
    identity = f'v1:{width}:{height}:{steps}:{bpp}:{cli}:{cli_stat.st_size}:{cli_stat.st_mtime_ns}'.encode()
    key = hashlib.sha256(identity + data).hexdigest()
    cached, skipped = cache / (key + '.ntc'), cache / (key + '.skip')
    if skipped.exists():
        print(f'NTC: cache skip, BC1={len(data)} bytes', file=sys.stderr)
        sys.stdout.buffer.write(data)
        return
    with tempfile.TemporaryDirectory(prefix='vodka-ntc-') as temp:
        temp = Path(temp)
        source, packed, decoded = temp / 'mip.png', temp / 'mip.ntc', temp / 'decoded'
        if cached.is_file():
            packed = cached
            print('NTC: compressed cache hit', file=sys.stderr)
        else:
            image.save(source)
            subprocess.run([str(cli), str(source), '--compress', '--saveCompressed=' + str(packed),
                            '--trainingSteps=' + steps, '--bitsPerPixel=' + bpp], check=True, stdout=sys.stderr)
            if packed.stat().st_size >= len(data):
                # A marker is enough: the original BC1 data remains authoritative.
                skipped.touch()
                print(f'NTC: skipped, BC1={len(data)} bytes NTC={packed.stat().st_size} bytes', file=sys.stderr)
                sys.stdout.buffer.write(data)
                return
            # Publish atomically so another streaming worker never sees a partial file.
            with tempfile.NamedTemporaryFile(dir=cache, prefix=key, suffix='.tmp', delete=False) as output:
                tmp = Path(output.name)
                try:
                    output.write(packed.read_bytes())
                    output.close()
                    os.replace(tmp, cached)
                finally:
                    tmp.unlink(missing_ok=True)
            packed = cached
        if os.environ.get('VODKA_NTC_PREPARE_ONLY') == '1':
            print(f'NTC: prepared cache, BC1={len(data)} bytes NTC={packed.stat().st_size} bytes', file=sys.stderr)
            return
        decoded.mkdir()
        subprocess.run([str(cli), str(packed), '--decompress', '--vk', '--no-coopVec',
                        '--saveImages=' + str(decoded), '--imageFormat=PNG'], check=True, stdout=sys.stderr)
        images = list(decoded.glob('*.png'))
        if len(images) != 1:
            raise ValueError(f'expected one decoded image, found {len(images)}')
        with Image.open(images[0]) as result:
            if result.size != (width, height):
                raise ValueError('NTC output dimensions changed')
            output = encode_bc1(result)
        print(f'NTC: BC1={len(data)} bytes NTC={packed.stat().st_size} bytes; BC1 upload={len(output)} bytes', file=sys.stderr)
        sys.stdout.buffer.write(output)


if __name__ == '__main__':
    main()
