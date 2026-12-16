"""Summarize VODKA present intervals from a runtime or launcher log."""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from itertools import groupby
import json
from pathlib import Path
import re
from statistics import median


START = re.compile(r"\bvodka build (?:version|build)=|^\[launcher\] Play (?:•|finished\b)")
BUILD = re.compile(r"VODKA-BUILD-ID:([a-fA-F0-9]{7,40})(?=[;-])")
REPORT = re.compile(
    r"\btimes between presents over ([0-9]{1,20}) frames:.*?\btotal interval ([0-9]{1,20}) us\b"
)
LONGEST = re.compile(r"\blongest ([0-9]{1,12}(?:\.[0-9]+)?);")
HITCH = "hitch: frame interval exceeded threshold"
TIMING = re.compile(
    r"\b((?:dt|present|dlssfg|prep|pre_prep|gpu_wait|thin_wait|reflex|frame_wait|heapfeed|pso_wait|"
    r"copies|copyback)_ms)=([0-9]{1,20}(?:\.[0-9]{1,6})?)(?=\s|$)"
)
TOTAL = re.compile(r"; hitches ([0-9]{1,20}) at threshold ([0-9]{1,20}) us\b")


@dataclass
class Window:
    frames: int
    us: int
    warnings: list[dict[str, float]]
    hitches: int | None
    threshold_us: int | None
    longest_ms: float | None


def windows(lines):
    warnings = []
    for line in lines:
        if HITCH in line:
            warnings.append({k: float(v) for k, v in TIMING.findall(line)})
            continue
        match = REPORT.search(line)
        if match:
            frames, us = map(int, match.groups())
            if not (0 < frames < 2**64 and 0 < us < 2**64):
                raise ValueError("invalid present totals")
            suffix = line[match.end():]
            hitches = threshold = None
            if suffix.startswith("; hitches"):
                total = TOTAL.match(suffix)
                if not total:
                    raise ValueError("incomplete hitch totals")
                hitches, threshold = map(int, total.groups())
                if hitches > frames or threshold >= 2**64 or (hitches and not threshold):
                    raise ValueError("invalid hitch totals")
            peak = LONGEST.search(match[0])
            yield Window(frames, us, warnings, hitches, threshold, float(peak[1]) if peak else None)
            warnings = []
    # Warnings after the final complete interval have no matching duration.


def hitch_summary(samples, us):
    # These counters can overlap, both across workers and within a wait.
    # Preserve missing fields as gaps rather than zero-time observations.
    fields = {}
    for window in samples:
        for warning in window.warnings:
            for name, value in warning.items():
                fields.setdefault(name, []).append(value)
    warnings = sum(len(w.warnings) for w in samples)
    thresholds = {w.threshold_us for w in samples}
    if len(thresholds) != 1:
        raise ValueError("hitch reporting changed within a run")
    threshold = thresholds.pop()
    # Legacy logs only contain individual warnings. Filtering can suppress
    # these, so never interpret their absence as proof of a smooth run.
    count = sum(w.hitches for w in samples) if threshold else None
    return {
        "threshold_us": threshold,
        "hitches": count,
        "hitches_per_minute": count * 60_000_000 / us if count is not None else None,
        "logged_warnings": warnings,
        "warning_timings": {
            name: {"samples": len(values), "median": median(values), "max": max(values)}
            for name, values in sorted(fields.items())
        },
    }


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


def segment(samples, start, count):
    if start < 1 or start > len(samples):
        raise ValueError(f"start window must be between 1 and {len(samples)}")
    if count is not None and (count < 1 or start - 1 + count > len(samples)):
        raise ValueError("requested window count exceeds the run or is not positive")
    end = len(samples) if count is None else start - 1 + count
    selected = samples[start - 1:end]
    measured = [(i, w.longest_ms) for i, w in enumerate(selected, start) if w.longest_ms is not None]
    peak = max(measured, key=lambda p: p[1]) if len(measured) == len(selected) else None
    return {
        "first_window": start,
        "last_window": end,
        "longest_interval_ms": peak[1] if peak else None,
        "longest_interval_window": peak[0] if peak else None,
        **summary(selected),
    }


def select(lines, run=None, list_runs=False, *, start=1, count=None):
    found = list(runs(lines))
    if not found:
        raise ValueError("no complete present windows with interval totals")
    if list_runs:
        if start != 1 or count is not None:
            raise ValueError("select one run before choosing windows")
        return [{"run": i, "build": build, **segment(samples, 1, None)}
                for i, (build, samples) in enumerate(found, 1)]
    if run is None:
        if len(found) > 1:
            raise ValueError("multiple runs found; use --list and select one with --run N")
        run = 1
    if not 1 <= run <= len(found):
        raise ValueError(f"run must be between 1 and {len(found)}")
    build, samples = found[run - 1]
    return {"run": run, "build": build, **segment(samples, start, count)}


def summary(samples):
    if not samples:
        raise ValueError("no complete present windows with interval totals")
    frames = sum(w.frames for w in samples)
    us = sum(w.us for w in samples)
    # The adjacent FPS line is a shorter, overlapping sample. Derive both
    # averages from the same complete windows, weighted by their actual size.
    return {
        **hitch_summary(samples, us),
        "windows": len(samples),
        "frames": frames,
        "duration_us": us,
        "present_fps": frames * 1_000_000 / us,
        "mean_interval_ms": us / (frames * 1000),
    }


def compare(baseline, candidate):
    """Report observed differences only. Inputs can have unequal durations."""
    threshold = baseline["threshold_us"]
    if threshold is None or candidate["threshold_us"] is None:
        reason = "unknown threshold"
    elif threshold == 0 or candidate["threshold_us"] == 0:
        reason = "hitch logging disabled"
    elif threshold != candidate["threshold_us"]:
        reason = "different hitch thresholds"
    else:
        reason = None
    return {
        "baseline": baseline,
        "candidate": candidate,
        "candidate_minus_baseline": {
            "present_fps": candidate["present_fps"] - baseline["present_fps"],
            "mean_interval_ms": candidate["mean_interval_ms"] - baseline["mean_interval_ms"],
            "hitches_per_minute": None if reason else (
                candidate["hitches_per_minute"] - baseline["hitches_per_minute"]
            ),
        },
        "hitch_comparison_skipped": reason,
    }


def read_log(path, **options):
    with path.open(encoding="utf-8-sig", errors="replace") as stream:
        return select(stream, **options)


def markdown(result):
    """Render a compact issue table without copying log text or file paths."""
    rows = [
        "| Run | Build | Windows | Seconds | Present FPS | Mean ms | Threshold ms | Hitches/min | Logged warnings |",
        "| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]

    def add(r, label=""):
        threshold = r["threshold_us"]
        limit = "unknown" if threshold is None else ("off" if not threshold else f"{threshold / 1000:g}")
        rate = r["hitches_per_minute"]
        value = "n/a" if rate is None else f"{rate:.2f}"
        rows.append(
            f"| {label}{r['run']} | {r['build'] or 'unknown'} | {r['first_window']}-{r['last_window']} "
            f"| {r['duration_us'] / 1e6:.2f} | {r['present_fps']:.2f} | {r['mean_interval_ms']:.2f} "
            f"| {limit} | {value} | {r['logged_warnings']} |"
        )

    if isinstance(result, list):
        for run in result:
            add(run)
    elif "baseline" in result:
        add(result["baseline"], "A ")
        add(result["candidate"], "B ")
        delta = result["candidate_minus_baseline"]
        rows.extend(["", f"B minus A gives {delta['present_fps']:+.2f} present FPS "
                         f"and {delta['mean_interval_ms']:+.2f} ms per interval."])
        if result["hitch_comparison_skipped"]:
            rows.append(f"Hitch comparison skipped ({result['hitch_comparison_skipped']}).")
        else:
            rows.append(f"Hitch rate changed by {delta['hitches_per_minute']:+.2f} per minute.")
    else:
        add(result)
    return "\n".join(rows)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--list", action="store_true", help="list runs with complete windows")
    selection.add_argument("--run", type=int, help="select one run, numbered from 1")
    parser.add_argument("--start-window", type=int, default=1, help="first complete window to include, from 1")
    parser.add_argument("--windows", type=int, help="require exactly this many complete windows")
    parser.add_argument("--compare", type=Path, help="candidate log, optionally the same file")
    parser.add_argument("--compare-run", type=int, help="run number in the candidate log")
    parser.add_argument("--compare-start-window", type=int, help="candidate start, defaults to --start-window")
    parser.add_argument("--markdown", action="store_true", help="print a compact table for a bug report")
    args = parser.parse_args(argv)
    if args.list and args.compare:
        parser.error("--list cannot be combined with --compare")
    if not args.compare and (args.compare_run is not None or args.compare_start_window is not None):
        parser.error("candidate options require --compare")
    try:
        report = read_log(args.log, run=args.run, list_runs=args.list, start=args.start_window, count=args.windows)
        if args.compare:
            start = args.start_window if args.compare_start_window is None else args.compare_start_window
            candidate = read_log(args.compare, run=args.compare_run, start=start, count=args.windows)
            report = compare(report, candidate)
        print(markdown(report) if args.markdown else json.dumps(report, indent=2, allow_nan=False))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
