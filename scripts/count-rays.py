"""Builds the replacement shaders that trace with counters in them, into a folder of their own.

    python scripts/count-rays.py [--dxc dxc.exe] [--out target/shader-replace-counted]

Run the title with LARP_SHADER_REPLACE=<that folder>. Every 30 seconds the log says, by program, the lanes
that traced, the candidates the queries gave them, the texture tests of those and the commits. The counters
cost time: take no times from such a run. Needs target/shader-replace, which the program's build makes.
"""

import argparse
import concurrent.futures
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

REPO = pathlib.Path(__file__).resolve().parent.parent
SOURCES = REPO / "shaders" / "replace"
HEADER = SOURCES / "ray_counts.hlsli"
# The counters' view, which some sources declare themselves.
OWN = re.compile(r"^RWByteAddressBuffer rt_counts : register\(u252, space1\);\r?$", re.M)
PROFILES = {"compute": "cs_6_6", "pixel": "ps_6_6", "vertex": "vs_6_6", "mesh": "ms_6_6"}


def newest_dxc():
    if os.environ.get("DXC"):
        return os.environ["DXC"]
    kits = pathlib.Path(r"C:\Program Files (x86)\Windows Kits\10\bin")
    found = sorted(kits.glob("*/x64/dxc.exe")) if kits.is_dir() else []
    return str(found[-1]) if found else "dxc"


def text(path):
    return path.read_text(encoding="utf-8", errors="replace")


def traces(source):
    """Whether it traces, itself or by an include."""
    code = text(source)
    parts = [code] + [text(SOURCES / name) for name in re.findall(r'#include "([^"]+)"', code) if (SOURCES / name).is_file()]
    return any(re.search(r"\.TraceRayInline\s*\(", part) for part in parts)


def build(dxc, out, scratch, number, source):
    code = OWN.sub("", text(source))
    name = source.name[: -len(".hlsl")]
    made = scratch / source.name
    made.write_text(f'#include "{HEADER.name}"\n#line 1 "{source.name}"\n{code}', encoding="utf-8")
    run = subprocess.run(
        [dxc, "-nologo", "-T", PROFILES[name.split(".")[1]], "-E", "main", "-HV", "2021", "-O3", "-Qstrip_reflect",
         "-I", str(SOURCES), "-DLARP_RT_COUNTS", f"-DRAY_COUNTS_PROGRAM={number}", str(made), "-Fo", str(out / f"{name}.dxil")],
        capture_output=True, text=True)
    return name, run.returncode, run.stderr


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--dxc", default=newest_dxc())
    args.add_argument("--out", type=pathlib.Path, default=REPO / "target" / "shader-replace-counted")
    args = args.parse_args()
    plain = REPO / "target" / "shader-replace"
    if not plain.is_dir():
        sys.exit(f"{plain} is not there: build the program first")
    args.out.mkdir(parents=True, exist_ok=True)
    for file in plain.iterdir():
        if file.is_file():
            shutil.copy2(file, args.out / file.name)
    sources = [s for s in sorted(SOURCES.glob("*.hlsl")) if traces(s)]
    failed = 0
    with tempfile.TemporaryDirectory() as scratch, concurrent.futures.ThreadPoolExecutor(4) as pool:
        jobs = [pool.submit(build, args.dxc, args.out, pathlib.Path(scratch), n, s) for n, s in enumerate(sources)]
        for job in jobs:
            name, code, said = job.result()
            if code:
                failed += 1
                print(f"{name}:\n{said}", file=sys.stderr)
    if failed:
        sys.exit(f"{failed} of {len(sources)} did not compile")
    lines = (f"{n} {s.name.split('.')[0]}\n" for n, s in enumerate(sources))
    (args.out / "rays.txt").write_text("".join(lines), encoding="utf-8")
    print(f"{len(sources)} programs counted: LARP_SHADER_REPLACE={args.out}")


if __name__ == "__main__":
    main()
