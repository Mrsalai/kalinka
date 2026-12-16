"""Summarize VODKA present intervals from a runtime or launcher log."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re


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
    args = parser.parse_args(argv)
    try:
        with args.log.open(encoding="utf-8-sig", errors="replace") as stream:
            report = summary(list(windows(stream)))
        print(json.dumps(report, indent=2, allow_nan=False))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
