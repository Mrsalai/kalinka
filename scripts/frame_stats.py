"""Summarize VODKA present intervals from a runtime or launcher log."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from itertools import groupby
import json
from pathlib import Path
import re


START = re.compile(r"\bvodka build (?:version|build)=|^\[launcher\] Play (?:•|finished\b)")
BUILD = re.compile(r"VODKA-BUILD-ID:([a-fA-F0-9]{7,40})(?=[;-])")
REPORT = re.compile(
    r"\btimes between presents over ([0-9]{1,20}) frames:.*?\btotal interval ([0-9]{1,20}) us\b"
)


@dataclass
class Window:
    frames: int
    us: int


def windows(lines):
    for line in lines:
        match = REPORT.search(line)
        if match:
            frames, us = map(int, match.groups())
            if not (0 < frames < 2**64 and 0 < us < 2**64):
                raise ValueError("invalid present totals")
            yield Window(frames, us)


def runs(lines):
    """Split at every launch, even when two consecutive runs use the same build."""
    build = None
    for header, group in groupby(lines, key=lambda line: bool(START.search(line))):
        if header:
            for line in group:
                match = BUILD.search(line)
                build = match[1] if match else None
        else:
            samples = list(windows(group))
            if samples:
                yield build, samples


def select(lines, run=None, list_runs=False):
    found = list(runs(lines))
    if not found:
        raise ValueError("no complete present windows with interval totals")
    if list_runs:
        return [{"run": i, "build": build, **summary(samples)}
                for i, (build, samples) in enumerate(found, 1)]
    if run is None:
        if len(found) > 1:
            raise ValueError("multiple runs found; use --list and select one with --run N")
        run = 1
    if not 1 <= run <= len(found):
        raise ValueError(f"run must be between 1 and {len(found)}")
    build, samples = found[run - 1]
    return {"run": run, "build": build, **summary(samples)}


def summary(samples):
    if not samples:
        raise ValueError("no complete present windows with interval totals")
    frames = sum(w.frames for w in samples)
    us = sum(w.us for w in samples)
    # The adjacent FPS line is a shorter, overlapping sample. Derive both
    # averages from the same complete windows, weighted by their actual size.
    return {
        "windows": len(samples),
        "frames": frames,
        "duration_us": us,
        "present_fps": frames * 1_000_000 / us,
        "mean_interval_ms": us / (frames * 1000),
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--list", action="store_true", help="list runs with complete windows")
    selection.add_argument("--run", type=int, help="select one run, numbered from 1")
    args = parser.parse_args(argv)
    try:
        with args.log.open(encoding="utf-8-sig", errors="replace") as stream:
            report = select(stream, args.run, args.list)
        print(json.dumps(report, indent=2, allow_nan=False))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
