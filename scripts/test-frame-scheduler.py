#!/usr/bin/env python3
"""Asset-free Linux tests of VODKA's actual C++ buffer/C ABI/Rust facade.
These checks do not execute D3D12, NGX, presentation, or game code.
"""
import argparse
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile


def run(args):
    print('+', shlex.join(map(str, args)), flush=True)
    subprocess.run(list(map(str, args)), check=True, timeout=180)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sanitize', action='store_true')
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    bridge = root / 'crates/larp-gpu/frame_scheduler'
    include = root / 'third-party/frame-scheduler/include'
    cxx = shlex.split(os.environ.get('CXX', 'g++'))
    rustc = shlex.split(os.environ.get('RUSTC', 'rustc'))
    if not shutil.which(cxx[0]) or not shutil.which(rustc[0]):
        parser.error('A native C++17 compiler, ar and rustc must be available on PATH')
    with tempfile.TemporaryDirectory(prefix='vodka-scheduler-test-') as temp:
        temp = Path(temp)
        base = [*cxx, '-std=c++17', '-Wall', '-Wextra', '-Werror', '-I', include]
        sanitizers = ['-fsanitize=address,undefined', '-fno-omit-frame-pointer'] if args.sanitize else []
        run([*base, *sanitizers, bridge/'test_bridge.cpp', bridge/'bridge.cpp', '-o', temp/'test-cpp'])
        run([temp/'test-cpp'])
        # The FFI test executes the real native bridge, not link stubs or a port.
        run([*base, '-c', bridge/'bridge.cpp', '-o', temp/'bridge.o'])
        run(['ar', 'rcs', temp/'libfsbridge.a', temp/'bridge.o'])
        run([*rustc, '--edition=2024', '--test', root/'crates/larp-gpu/src/dlssfg/scheduler_core.rs',
             '-L', temp, '-l', 'static=fsbridge', '-l', 'stdc++', '-o', temp/'test-rust'])
        run([temp/'test-rust'])
    print('PASS: actual C++ scheduler bridge and Rust FFI; GPU/game validation excluded')


if __name__ == '__main__':
    main()
