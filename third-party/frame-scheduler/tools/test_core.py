"""Build and exercise the offline C++17 core using GCC or Clang."""
import argparse
import os
from pathlib import Path
import shlex
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--sanitize', action='store_true', help='enable ASan and UBSan')
    args = parser.parse_args()
    build = ROOT / 'build'
    build.mkdir(exist_ok=True)
    compiler = shlex.split(os.environ.get('CXX', 'g++'))
    flags = ['-std=c++17', '-Wall', '-Wextra', '-Wpedantic', '-Werror', '-Iinclude']
    if args.sanitize:
        flags += ['-fsanitize=address,undefined', '-fno-omit-frame-pointer', '-g']
    for source, name in [('tests/core_tests.cpp', 'core_tests'),
                         ('tests/percentile_tests.cpp', 'percentile_tests'),
                         ('tools/replay_synthetic.cpp', 'replay_synthetic')]:
        output = build / (name + ('.exe' if os.name == 'nt' else ''))
        subprocess.run(compiler + flags + [source, '-o', str(output)], cwd=ROOT, check=True)
    for name in ('core_tests', 'percentile_tests'):
        subprocess.run([str(build / (name + ('.exe' if os.name == 'nt' else '')))],
                       cwd=ROOT, check=True)
    subprocess.run([sys.executable, '-m', 'unittest', 'discover', '-s', 'tests',
                    '-p', 'test_*.py', '-v'], cwd=ROOT, check=True)


if __name__ == '__main__':
    main()
