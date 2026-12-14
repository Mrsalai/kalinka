"""Summarise VODKA frame, hitch and GPU timing logs, and compare two sets of runs.

Reads the runtime's tracing output: a captured stderr log, or launcher.log with its
`[stderr] ` / `[stdout] ` prefixes. ANSI colour codes are ignored. Each file should
hold one session; several files on one side are pooled (use two sessions or more per
side, one hitch can decide a single session's 1% low).

Lines read (crates/larp-gpu/src):
  host.rs       `N fps, N ms/frame (N ms preparing: copies ...)`, every 5 s
  host.rs       `times between presents over N frames: shortest ...`, every 5 s
  host.rs       `hitch: frame interval exceeded threshold dt_ms=... copies_ms=...`
  dlssfg.rs     `DLSS frame generation: paused for frame reason=...`
  make.rs       `pipeline: stall on draw/dispatch ms=... kind=...`
  host.rs       `host submission: slow, over 250 ms ms=...`
  cardmem.rs    `card memory summary ... card_mb=... budget_mb=...`
  cardzones.rs  `the card's time by what ran (LARP_CARD_TIMES), ...`

Frame-time percentiles are rebuilt from the 5-second interval lines: each window's
shortest, median, 95th, 99th and longest interval are placed at the ranks the runtime
read them from, joined linearly, then pooled. The 1% low is 1000 / the frame-weighted
mean of the windows' 99th percentiles (exact per window; the pooled tail between a
window's 99th percentile and its longest interval is interpolated). Hitch counts at or above the logged hitch threshold
(LARP_HITCH_MS, 65 ms by default) are exact counts of hitch lines; counts below it are
estimates from the rebuilt distribution and are marked as such.

Exit codes: 0 success, 1 regression found with --fail-on-regression, 2 bad input.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from datetime import datetime, timezone
import html
import json
import math
from pathlib import Path
import re
from statistics import mean, median
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
SOURCE_PREFIX = re.compile(r"^\[(?:stderr|stdout|launcher)\] ")
HEADER = re.compile(
    r"^(?P<ts>\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?)\s+"
    r"(?P<level>TRACE|DEBUG|INFO|WARN|ERROR)\s+(?P<target>[\w:]+):\s(?P<msg>.*)$"
)
FIELD = re.compile(r'(?<![\w.])([a-z_][a-z0-9_]*)=("(?:[^"\\]|\\.)*"|\S+)')
NUM = r"-?\d+(?:\.\d+)?"
FRAME = re.compile(
    rf"(?P<fps>{NUM}) fps, (?P<ms>{NUM}) ms/frame \((?P<cpu>{NUM}) ms preparing: copies (?P<copy_ms>{NUM}) ms "
    rf"(?P<copy_mb>{NUM}) MB; (?P<gpu>{NUM}) ms on the GPU; (?P<back_ms>{NUM}) ms copying back (?P<back_mb>{NUM}) MB\), "
    rf"(?P<draws>{NUM}) draws/frame(?:; dropped per frame: (?P<dropped>{NUM}) without a host pipeline "
    rf"\((?P<making>\d+) being made\), (?P<indirect>{NUM}) indirect executions)?"
)
INTERVALS = re.compile(
    rf"times between presents over (?P<frames>\d+) frames: shortest (?P<min>{NUM}) ms, median (?P<p50>{NUM}), "
    rf"95th percentile (?P<p95>{NUM}), 99th (?P<p99>{NUM}), longest (?P<max>{NUM}); change from one to the next: "
    rf"median (?P<d50>{NUM}) ms, 95th percentile (?P<d95>{NUM}), largest (?P<dmax>{NUM}); total interval (?P<total_us>\d+) us"
)
CARD_TIMES = re.compile(
    rf"the card's time by what ran \(LARP_CARD_TIMES\), per frame over (?P<frames>\d+) frames: graphics queue "
    rf"(?P<graphics>{NUM}) ms in \d+ kinds, compute queue (?P<compute>{NUM}) ms in \d+ kinds, {NUM} marks not taken "
    r"\(list full\); the heaviest as ms a frame \(stretches a frame, the longest stretch in ms\): (?P<heaviest>.*?); "
    r"the draws of all pipelines by their last stage's program \(the pixel program where there is one\), the "
    r"heaviest thirty of \d+ as ms a frame: (?P<draws>.*)$"
)
KIND_ENTRY = re.compile(rf"^(?P<name>.+) (?P<ms>{NUM}) \((?P<n>{NUM}), (?P<longest>{NUM})\)$")
PROGRAM_ENTRY = re.compile(rf"^(?P<name>.+) (?P<ms>{NUM})$")
QUEUE_GAP = "between lists"

HITCH_MSG = "hitch: frame interval exceeded threshold"
FG_PAUSE_MSG = "DLSS frame generation: paused for frame"
PSO_STALL_MSG = "pipeline: stall on draw/dispatch"
PSO_STILL_WAITING_MSG = "pipeline: a draw or dispatch is still waiting for it"
SLOW_SUBMIT_MSG = "host submission: slow, over 250 ms"
CARD_MEMORY_MSG = "card memory summary"

HITCH_LIMITS_MS = (33, 50, 65, 100)
DEFAULT_HITCH_THRESHOLD_MS = 65.0
PSO_SLOW_MS = 100
TOP_SHADERS = 20
PERCENTILE_POINTS = (50, 75, 90, 95, 99, 99.5, 99.9, 100)
WINDOW_SHARES = (0.0, 0.5, 0.95, 0.99, 1.0)


# ---------------------------------------------------------------- parsing


def fields(text):
    """Tracing's `key=value` fields after the message, values unquoted."""
    out = {}
    for key, value in FIELD.findall(text):
        if value.startswith('"') and value.endswith('"') and len(value) >= 2:
            value = value[1:-1].replace('\\"', '"')
        out[key] = value
    return out


def number(value, default=None):
    try:
        result = float(value)
    except (TypeError, ValueError):
        return default
    return result if math.isfinite(result) else default


def split_line(raw):
    """(message, timestamp or None) of one log line."""
    line = SOURCE_PREFIX.sub("", ANSI.sub("", raw.rstrip("\r\n")))
    match = HEADER.match(line)
    if match:
        return match["msg"], match["ts"]
    return line, None


def after(msg, mark):
    """The text after `mark` in a message, or None. Searched, not anchored: spans
    can sit between the level and the message."""
    pos = msg.find(mark)
    return None if pos < 0 else msg[pos + len(mark):]


class Session:
    """What one log file says, after the warm-up cut."""

    def __init__(self, path):
        self.path = str(path)
        self.frames = []        # frame lines (dicts of floats)
        self.windows = []       # interval lines (dicts), each with "t_end_s"
        self.hitches = []       # hitch fields (dicts of floats)
        self.fg_pauses = Counter()
        self.pso_stalls = []    # (ms, kind)
        self.pso_still_waiting = 0
        self.slow_submissions = []
        self.card_memory = []   # dicts with card_mb, budget_mb, target_mb
        self.card_reports = []  # (graphics_ms, compute_ms, {kind: (ms, n, longest)}, {program: ms})
        self.first_ts = self.last_ts = None
        self.lines = 0


def parse_card_times(match):
    kinds, programs = {}, {}
    for entry in filter(None, (e.strip() for e in match["heaviest"].split("; "))):
        m = KIND_ENTRY.match(entry)
        if m:
            kinds[m["name"]] = (float(m["ms"]), float(m["n"]), float(m["longest"]))
    for entry in filter(None, (e.strip() for e in match["draws"].split("; "))):
        m = PROGRAM_ENTRY.match(entry)
        if m:
            programs[m["name"]] = float(m["ms"])
    return float(match["graphics"]), float(match["compute"]), kinds, programs


def parse_session(path, lines, skip_seconds=0.0, start_after=None):
    """One session. `start_after` (a compiled regex) starts the measured part at its
    first matching line; `skip_seconds` then drops that much presented time."""
    session = Session(path)
    started = start_after is None
    clock_us = 0  # presented time since the start, from the interval lines
    skip_us = int(skip_seconds * 1e6)
    for raw in lines:
        msg, ts = split_line(raw)
        if not started:
            started = bool(start_after.search(msg))
            continue
        session.lines += 1
        m = INTERVALS.search(msg)
        if m:
            window = {k: float(v) for k, v in m.groupdict().items()}
            window["frames"] = int(m["frames"])
            clock_us += int(m["total_us"])
            if clock_us <= skip_us:
                continue
            window["t_end_s"] = (clock_us - skip_us) / 1e6
            session.windows.append(window)
            continue
        if clock_us < skip_us:
            continue
        if ts:
            session.first_ts = session.first_ts or ts
            session.last_ts = ts
        m = FRAME.search(msg)
        if m:
            session.frames.append({k: float(v) for k, v in m.groupdict().items() if v is not None})
        elif (rest := after(msg, HITCH_MSG)) is not None:
            values = {k: number(v) for k, v in fields(rest).items()}
            if values.get("dt_ms") is not None:
                session.hitches.append({k: v for k, v in values.items() if v is not None})
        elif (rest := after(msg, FG_PAUSE_MSG)) is not None:
            session.fg_pauses[fields(rest).get("reason", "unknown")] += 1
        elif (rest := after(msg, PSO_STALL_MSG)) is not None:
            f = fields(rest)
            ms = number(f.get("ms"))
            if ms is not None:
                session.pso_stalls.append((ms, f.get("kind", "unknown")))
        elif after(msg, PSO_STILL_WAITING_MSG) is not None:
            session.pso_still_waiting += 1
        elif (rest := after(msg, SLOW_SUBMIT_MSG)) is not None:
            ms = number(fields(rest).get("ms"))
            if ms is not None:
                session.slow_submissions.append(ms)
        elif (rest := after(msg, CARD_MEMORY_MSG)) is not None:
            f = fields(rest)
            entry = {k: number(f.get(k)) for k in ("card_mb", "budget_mb", "target_mb")}
            if entry["card_mb"] is not None:
                session.card_memory.append(entry)
        else:
            m = CARD_TIMES.search(msg)
            if m:
                session.card_reports.append(parse_card_times(m))
    return session


def expand_paths(paths):
    files = []
    for path in map(Path, paths):
        if path.is_dir():
            found = sorted(p for p in path.iterdir() if p.is_file() and p.suffix.lower() in (".log", ".txt"))
            if not found:
                raise ValueError(f"no .log or .txt files in {path}")
            files.extend(found)
        elif path.is_file():
            files.append(path)
        else:
            raise ValueError(f"no such log file or directory: {path}")
    return files


def load_sessions(paths, skip_seconds=0.0, start_after=None):
    sessions = []
    for path in expand_paths(paths):
        with open(path, encoding="utf-8", errors="replace") as stream:
            sessions.append(parse_session(path, stream, skip_seconds, start_after))
    return sessions


# ---------------------------------------------------------------- statistics


def percentile(values, share):
    """Nearest rank; `share` 1.0 is the maximum."""
    ordered = sorted(values)
    return ordered[max(0, math.ceil(share * len(ordered)) - 1)]


def expand_window(window):
    """The window's intervals rebuilt from its five quantiles, in ms. Matches the
    runtime's index `round((n - 1) * share)`, so the longest interval is exact."""
    values = (window["min"], window["p50"], window["p95"], window["p99"], window["max"])
    n = window["frames"]
    if n <= 1:
        return [values[-1]] * n
    # Rust's f64::round rounds halves away from zero.
    knots = {}
    for share, value in zip(WINDOW_SHARES, values):
        knots[math.floor((n - 1) * share + 0.5)] = value
    indices = sorted(knots)
    out = []
    for lo, hi in zip(indices, indices[1:]):
        out.extend(knots[lo] + (knots[hi] - knots[lo]) * (i - lo) / (hi - lo) for i in range(lo, hi))
    out.append(knots[indices[-1]])
    return out


def rnd(value, places=3):
    return None if value is None else round(value, places)


def spread(values):
    if not values:
        return None
    return {"median": rnd(median(values)), "mean": rnd(mean(values)), "p99": rnd(percentile(values, 0.99)),
            "max": rnd(max(values)), "samples": len(values)}


def summarize(sessions, label, hitch_threshold_ms=DEFAULT_HITCH_THRESHOLD_MS):
    """Pooled metrics of one side (one or more sessions)."""
    frames = [f for s in sessions for f in s.frames]
    windows = [w for s in sessions for w in s.windows]
    hitches = [h for s in sessions for h in s.hitches]
    if not frames and not windows:
        raise ValueError(f"{label}: no frame or present-interval lines in {', '.join(s.path for s in sessions)}")

    intervals = [ms for w in windows for ms in expand_window(w)]
    total_us = sum(w["total_us"] for w in windows)
    frame_time = None
    if intervals:
        frame_time = {f"p{p:g}": rnd(percentile(intervals, p / 100)) for p in PERCENTILE_POINTS}
        frame_time["frames"] = len(intervals)
    elif frames:
        per_line = [f["ms"] for f in frames]
        frame_time = {f"p{p:g}": rnd(percentile(per_line, p / 100)) for p in PERCENTILE_POINTS}
        frame_time["frames"] = None
    # The windows' own 95th and 99th percentiles are exact; their frame-weighted
    # mean is steadier than a pooled rebuild, whose tail between each window's
    # 99th percentile and longest interval is unknown.
    frame_count = sum(w["frames"] for w in windows)
    for key in ("p95", "p99"):
        frame_time[f"window_{key}_mean"] = (
            rnd(sum(w[key] * w["frames"] for w in windows) / frame_count) if frame_count else frame_time[key])
    fps_samples = [f["fps"] for f in frames]
    p99, p999 = frame_time["window_p99_mean"], frame_time["p99.9"]
    fps = {
        "median": rnd(median(fps_samples) if fps_samples else 1000 / frame_time["p50"]),
        "mean": rnd(len(intervals) / (total_us / 1e6) if total_us else mean(fps_samples)),
        "low_1pct": rnd(1000 / p99) if p99 else None,
        "low_0_1pct": rnd(1000 / p999) if p999 else None,
        "samples": len(fps_samples),
    }
    minutes = total_us / 6e7 if total_us else (len(frames) * 5 / 60 if frames else None)

    # A threshold below the default shows in the hitch lines themselves.
    threshold = min([hitch_threshold_ms] + [h["dt_ms"] for h in hitches])
    buckets = {}
    for limit in HITCH_LIMITS_MS:
        if limit >= threshold:
            count, source = sum(h["dt_ms"] > limit for h in hitches), "hitch lines"
        else:
            count, source = sum(ms > limit for ms in intervals), "estimated from interval lines"
        buckets[f">{limit}ms"] = {"count": count, "per_minute": rnd(count / minutes) if minutes else None,
                                  "source": source}
    copies = {}
    for key in ("copies_ms", "copies_mb", "copyback_ms", "copyback_mb", "pso_wait_ms", "gpu_wait_ms", "prep_ms"):
        values = [h[key] for h in hitches if key in h]
        copies[key] = {"total": rnd(sum(values)), "max": rnd(max(values, default=0.0))}

    pauses = Counter()
    for s in sessions:
        pauses.update(s.fg_pauses)
    stalls = [st for s in sessions for st in s.pso_stalls]
    memory = [m for s in sessions for m in s.card_memory]
    peak = max(memory, key=lambda m: m["card_mb"], default=None)
    slow_submissions = [ms for s in sessions for ms in s.slow_submissions]

    return {
        "label": label,
        "sessions": [session_brief(s) for s in sessions],
        "measured_minutes": rnd(minutes),
        "fps": fps,
        "frame_time_ms": frame_time,
        "cpu_prep_ms": spread([f["cpu"] for f in frames]),
        "gpu_ms": spread([f["gpu"] for f in frames]),
        "draws_per_frame": spread([f["draws"] for f in frames]),
        "copies_per_frame": {
            "copies_ms": spread([f["copy_ms"] for f in frames]),
            "copies_mb": spread([f["copy_mb"] for f in frames]),
            "copyback_ms": spread([f["back_ms"] for f in frames]),
            "copyback_mb": spread([f["back_mb"] for f in frames]),
        },
        "hitches": {
            "log_threshold_ms": rnd(threshold),
            "lines": len(hitches),
            "max_ms": rnd(max((h["dt_ms"] for h in hitches), default=0.0)),
            "buckets": buckets,
            "during_hitches": copies,
        },
        "frame_generation_pauses": {"total": sum(pauses.values()), "by_reason": dict(sorted(pauses.items()))},
        "vram": {
            "peak_card_mb": rnd(peak["card_mb"]) if peak else None,
            "budget_mb_at_peak": rnd(peak["budget_mb"]) if peak else None,
            "peak_budget_pct": rnd(100 * peak["card_mb"] / peak["budget_mb"], 1)
            if peak and peak["budget_mb"] else None,
            "samples": len(memory),
        },
        "pso_stalls": {
            "count": len(stalls),
            f"over_{PSO_SLOW_MS}ms": sum(ms > PSO_SLOW_MS for ms, _ in stalls),
            "max_ms": rnd(max((ms for ms, _ in stalls), default=0.0)),
            "total_ms": rnd(sum(ms for ms, _ in stalls)),
            "by_kind": dict(sorted(Counter(kind for _, kind in stalls).items())),
            "still_waiting_warnings": sum(s.pso_still_waiting for s in sessions),
            "slow_submissions": len(slow_submissions),
        },
        "gpu": gpu_summary([r for s in sessions for r in s.card_reports]),
        "timeline": [
            {"t_s": rnd(w["t_end_s"] + offset, 1), "p50": w["p50"], "p99": w["p99"], "max": w["max"]}
            for w, offset in timeline(sessions)
        ],
    }


def timeline(sessions):
    """Interval windows of all sessions back to back."""
    offset = 0.0
    for s in sessions:
        for w in s.windows:
            yield w, offset
        if s.windows:
            offset += s.windows[-1]["t_end_s"]


def session_brief(session):
    fps = [f["fps"] for f in session.frames]
    intervals = [ms for w in session.windows for ms in expand_window(w)]
    return {
        "path": session.path,
        "frame_lines": len(session.frames),
        "interval_windows": len(session.windows),
        "median_fps": rnd(median(fps)) if fps else None,
        "p99_ms": rnd(percentile(intervals, 0.99)) if intervals else None,
        "hitch_lines": len(session.hitches),
        "first_timestamp": session.first_ts,
        "last_timestamp": session.last_ts,
    }


def gpu_summary(reports):
    """Per kind of work and per last-stage program: mean and peak ms a frame over the
    LARP_CARD_TIMES reports that list it (one outside the top 40 is left out, not 0)."""
    if not reports:
        return {"reports": 0, "graphics_queue_ms": None, "compute_queue_ms": None, "kinds": [],
                "queue_gaps": [], "programs": []}
    kinds, programs = defaultdict(list), defaultdict(list)
    longest = defaultdict(float)
    for _, _, report_kinds, report_programs in reports:
        for name, (ms, _, long_ms) in report_kinds.items():
            kinds[name].append(ms)
            longest[name] = max(longest[name], long_ms)
        for name, ms in report_programs.items():
            programs[name].append(ms)

    def table(series, gaps):
        rows = [
            {"name": name, "avg_ms": rnd(mean(v)), "peak_ms": rnd(max(v)), "reports": len(v),
             **({"longest_stretch_ms": rnd(longest[name])} if name in longest else {})}
            for name, v in series.items() if name.startswith(QUEUE_GAP) == gaps
        ]
        rows.sort(key=lambda r: (-r["avg_ms"], r["name"]))
        return rows

    return {
        "reports": len(reports),
        "graphics_queue_ms": spread([r[0] for r in reports]),
        "compute_queue_ms": spread([r[1] for r in reports]),
        "kinds": table(kinds, False)[:TOP_SHADERS],
        "queue_gaps": table(kinds, True)[:TOP_SHADERS],
        "programs": table(programs, False)[:TOP_SHADERS],
    }


# ---------------------------------------------------------------- comparison

# (path in a summary, label, True when higher is better)
METRICS = (
    (("fps", "median"), "Median FPS", True),
    (("fps", "mean"), "Mean FPS", True),
    (("fps", "low_1pct"), "1% low FPS", True),
    (("fps", "low_0_1pct"), "0.1% low FPS", True),
    (("frame_time_ms", "p50"), "Frame time p50 (ms)", False),
    (("frame_time_ms", "p95"), "Frame time p95 (ms)", False),
    (("frame_time_ms", "window_p99_mean"), "Frame time p99, window mean (ms)", False),
    (("frame_time_ms", "p99"), "Frame time p99, pooled (ms)", False),
    (("frame_time_ms", "p99.9"), "Frame time p99.9 (ms)", False),
    (("frame_time_ms", "p100"), "Longest frame (ms)", False),
    (("cpu_prep_ms", "median"), "CPU prep median (ms)", False),
    (("cpu_prep_ms", "p99"), "CPU prep p99 (ms)", False),
    (("gpu_ms", "median"), "GPU wait median (ms)", False),
    (("hitches", "buckets", ">33ms", "per_minute"), "Hitches >33 ms /min", False),
    (("hitches", "buckets", ">50ms", "per_minute"), "Hitches >50 ms /min", False),
    (("hitches", "buckets", ">65ms", "per_minute"), "Hitches >65 ms /min", False),
    (("hitches", "buckets", ">100ms", "per_minute"), "Hitches >100 ms /min", False),
    (("hitches", "during_hitches", "copies_ms", "total"), "Copies during hitches (ms)", False),
    (("hitches", "during_hitches", "copyback_ms", "total"), "Copy-back during hitches (ms)", False),
    (("frame_generation_pauses", "total"), "Frame generation pauses", False),
    (("vram", "peak_card_mb"), "Peak VRAM (MB)", False),
    (("pso_stalls", "count"), "PSO stalls >=50 ms", False),
    (("pso_stalls", "max_ms"), "Longest PSO stall (ms)", False),
    (("gpu", "graphics_queue_ms", "mean"), "Graphics queue (ms/frame)", False),
)


def lookup(data, path):
    for key in path:
        if not isinstance(data, dict) or key not in data:
            return None
        data = data[key]
    return data


def delta(base, cand):
    if base is None or cand is None:
        return None, None
    change = cand - base
    return rnd(change), (rnd(100 * change / base, 2) if base else None)


def compare_tables(base_rows, cand_rows):
    base = {r["name"]: r for r in base_rows}
    cand = {r["name"]: r for r in cand_rows}
    rows = []
    for name in base.keys() | cand.keys():
        b, c = base.get(name, {}), cand.get(name, {})
        d, pct = delta(b.get("avg_ms"), c.get("avg_ms"))
        rows.append({"name": name, "baseline_avg_ms": b.get("avg_ms"), "candidate_avg_ms": c.get("avg_ms"),
                     "baseline_peak_ms": b.get("peak_ms"), "candidate_peak_ms": c.get("peak_ms"),
                     "delta_avg_ms": d, "delta_avg_pct": pct})
    rows.sort(key=lambda r: (-max(r["baseline_avg_ms"] or 0, r["candidate_avg_ms"] or 0), r["name"]))
    return rows[:TOP_SHADERS]


def gates(base, cand, limits):
    """Regression gates. Each: passed True/False, or None when a side lacks the data."""
    out = []

    def drop_gate(name, path, limit):
        b, c = lookup(base, path), lookup(cand, path)
        _, pct = delta(b, c)
        passed = None if pct is None else pct >= -limit
        out.append({"gate": name, "baseline": b, "candidate": c, "change_pct": pct,
                    "limit": f"drop <= {limit:g}%", "passed": passed})

    drop_gate("median_fps", ("fps", "median"), limits.max_fps_drop_pct)
    drop_gate("low_1pct_fps", ("fps", "low_1pct"), limits.max_low_drop_pct)
    if limits.max_low01_drop_pct is not None:
        drop_gate("low_0_1pct_fps", ("fps", "low_0_1pct"), limits.max_low01_drop_pct)
    if limits.max_p99_increase_pct is not None:
        path = ("frame_time_ms", "window_p99_mean")
        b, c = lookup(base, path), lookup(cand, path)
        _, pct = delta(b, c)
        out.append({"gate": "p99_frame_time", "baseline": b, "candidate": c, "change_pct": pct,
                    "limit": f"rise <= {limits.max_p99_increase_pct:g}%",
                    "passed": None if pct is None else pct <= limits.max_p99_increase_pct})
    # Hitch counts over the baseline's measured time, so runs of unequal length compare.
    b = lookup(base, ("hitches", "buckets", ">65ms", "count"))
    c = lookup(cand, ("hitches", "buckets", ">65ms", "count"))
    bm, cm = base.get("measured_minutes"), cand.get("measured_minutes")
    scaled = c * bm / cm if bm and cm else c
    out.append({"gate": "hitches_over_65ms", "baseline": b, "candidate": c,
                "candidate_scaled_to_baseline_time": rnd(scaled, 2),
                "limit": f"increase <= {limits.max_hitch_increase:g}",
                "passed": scaled - b <= limits.max_hitch_increase + 1e-9})
    return out


def compare(base, cand, limits):
    metrics = []
    for path, label, higher_better in METRICS:
        b, c = lookup(base, path), lookup(cand, path)
        d, pct = delta(b, c)
        better = None if not d else (d > 0) == higher_better
        metrics.append({"metric": label, "key": ".".join(path), "baseline": b, "candidate": c,
                        "delta": d, "delta_pct": pct, "better": better})
    reasons = sorted(set(base["frame_generation_pauses"]["by_reason"]) | set(cand["frame_generation_pauses"]["by_reason"]))
    checked = gates(base, cand, limits)
    return {
        "metrics": metrics,
        "frame_generation_pauses": [
            {"reason": r, "baseline": base["frame_generation_pauses"]["by_reason"].get(r, 0),
             "candidate": cand["frame_generation_pauses"]["by_reason"].get(r, 0)} for r in reasons
        ],
        "gpu_kinds": compare_tables(base["gpu"]["kinds"], cand["gpu"]["kinds"]),
        "gpu_programs": compare_tables(base["gpu"]["programs"], cand["gpu"]["programs"]),
        "gates": checked,
        "regression": any(g["passed"] is False for g in checked),
        "missing_gate_data": [g["gate"] for g in checked if g["passed"] is None],
    }


# ---------------------------------------------------------------- text output


def fmt(value, places=1):
    if value is None:
        return "-"
    if isinstance(value, float):
        return f"{value:.{places}f}"
    return str(value)


def text_report(result):
    lines = []
    runs = [result["baseline"], result["candidate"]] if "comparison" in result else [result["run"]]
    for run in runs:
        ft = run["frame_time_ms"]
        lines.append(
            f"{run['label']}: {len(run['sessions'])} session(s), {fmt(run['measured_minutes'])} min; "
            f"FPS median {fmt(run['fps']['median'])}, mean {fmt(run['fps']['mean'])}, "
            f"1% low {fmt(run['fps']['low_1pct'])}, 0.1% low {fmt(run['fps']['low_0_1pct'])}; "
            f"frame time p99 {fmt(ft['window_p99_mean'])} ms, p99.9 {fmt(ft['p99.9'])} ms; "
            f"hitches >65 ms {run['hitches']['buckets']['>65ms']['count']}, "
            f"PSO stalls {run['pso_stalls']['count']}, FG pauses {run['frame_generation_pauses']['total']}"
        )
    if "comparison" in result:
        comparison = result["comparison"]
        for g in comparison["gates"]:
            state = {True: "pass", False: "REGRESSION", None: "no data"}[g["passed"]]
            lines.append(f"  gate {g['gate']}: {state} ({fmt(g['baseline'])} -> {fmt(g['candidate'])}, {g['limit']})")
        lines.append("verdict: " + ("REGRESSION" if comparison["regression"] else "no regression beyond the gates"))
    return "\n".join(lines)


# ---------------------------------------------------------------- HTML output

COLORS = ("#338ced", "#e76624")  # categorical slots 1 and 2, dark mode (validated pair)
STYLE = """
:root{color-scheme:dark;--page:#0b0b0b;--surface:#191919;--ink:#efefef;--ink2:#9c9c9c;--grid:#303030;
--axis:#474747;--ring:rgba(255,255,255,.10);--good:#53c556;--bad:#dc3c3d;--warn:#fbb315}
*{box-sizing:border-box}body{margin:0;background:var(--page);color:var(--ink);
font:14px/1.45 system-ui,-apple-system,"Segoe UI",sans-serif}main{max-width:1180px;margin:0 auto;padding:24px}
h1{font-size:22px;margin:0 0 4px}h2{font-size:16px;margin:28px 0 10px}p.sub{color:var(--ink2);margin:0 0 16px}
.card{background:var(--surface);border:1px solid var(--ring);border-radius:10px;padding:16px;margin:12px 0;overflow-x:auto}
table{border-collapse:collapse;width:100%;font-variant-numeric:tabular-nums}th,td{padding:5px 10px;text-align:right;
border-bottom:1px solid var(--grid);white-space:nowrap}th{color:var(--ink2);font-weight:600}
td:first-child,th:first-child{text-align:left;white-space:normal;word-break:break-all}
.good{color:var(--good)}.bad{color:var(--bad)}.muted{color:var(--ink2)}
.verdict{display:inline-block;padding:6px 12px;border-radius:6px;font-weight:600;border:1px solid var(--ring)}
.legend{display:flex;gap:18px;color:var(--ink2);margin:0 0 6px}.legend i{display:inline-block;width:12px;height:12px;
border-radius:3px;margin-right:6px;vertical-align:-1px}
svg text{fill:var(--ink2);font-size:11px}svg .hit:hover+circle,svg circle:hover{stroke:var(--ink);stroke-width:2}
.grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(520px,1fr));gap:12px}
"""


def esc(value):
    return html.escape(str(value), quote=True)


def nice_max(value):
    if value <= 0:
        return 1.0
    exp = 10 ** math.floor(math.log10(value))
    for step in (1, 2, 2.5, 5, 10):
        if step * exp >= value:
            return step * exp
    return 10 * exp


def axis_frame(width, height, pad, y_max, unit):
    parts = []
    for i in range(5):
        value = y_max * i / 4
        y = height - pad[2] - (height - pad[0] - pad[2]) * i / 4
        parts.append(f'<line x1="{pad[3]}" x2="{width - pad[1]}" y1="{y:.1f}" y2="{y:.1f}" '
                     f'stroke="var(--grid)" stroke-width="1"/>')
        parts.append(f'<text x="{pad[3] - 6}" y="{y + 4:.1f}" text-anchor="end">{value:g}{unit}</text>')
    parts.append(f'<line x1="{pad[3]}" x2="{width - pad[1]}" y1="{height - pad[2]}" y2="{height - pad[2]}" '
                 f'stroke="var(--axis)" stroke-width="1"/>')
    return parts


def line_chart(series, x_labels, title, unit="ms"):
    """series: [(name, color, [y or None])] over ordinal x labels."""
    width, height, pad = 560, 260, (16, 16, 34, 52)
    values = [v for _, _, ys in series for v in ys if v is not None]
    y_max = nice_max(max(values, default=1.0))
    n = max(len(ys) for _, _, ys in series)
    span = width - pad[1] - pad[3]

    def x_at(i):
        return pad[3] + (span * i / (n - 1) if n > 1 else span / 2)

    def y_at(v):
        return height - pad[2] - (height - pad[0] - pad[2]) * v / y_max

    parts = [f'<svg viewBox="0 0 {width} {height}" width="100%" role="img" aria-label="{esc(title)}">']
    parts += axis_frame(width, height, pad, y_max, unit)
    step = max(1, len(x_labels) // 8)
    for i, label in enumerate(x_labels):
        if i % step == 0 or i == len(x_labels) - 1:
            parts.append(f'<text x="{x_at(i):.1f}" y="{height - pad[2] + 16}" text-anchor="middle">{esc(label)}</text>')
    for name, color, ys in series:
        points = [(x_at(i), y_at(v), v, i) for i, v in enumerate(ys) if v is not None]
        if len(points) > 1:
            path = " ".join(f"{x:.1f},{y:.1f}" for x, y, _, _ in points)
            parts.append(f'<polyline points="{path}" fill="none" stroke="{color}" stroke-width="2" '
                         f'stroke-linejoin="round"/>')
        markers = len(points) <= 40
        for x, y, v, i in points:
            tip = f"{esc(name)}: {esc(x_labels[i])} - {v:.2f} {unit}"
            parts.append(f'<circle class="hit" cx="{x:.1f}" cy="{y:.1f}" r="9" fill="transparent"><title>{tip}</title></circle>')
            if markers:
                parts.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="4" fill="{color}" stroke="var(--surface)" '
                             f'stroke-width="2"><title>{tip}</title></circle>')
    parts.append("</svg>")
    return "".join(parts)


def bar_chart(categories, series, title, unit="ms", places=2):
    """Horizontal grouped bars: categories [label], series [(name, color, [value or None])]."""
    row = 12 * len(series) + 10
    width, pad_left, pad_right = 760, 300, 60
    height = 20 + row * len(categories)
    values = [v for _, _, vs in series for v in vs if v]
    x_max = nice_max(max(values, default=1.0))
    span = width - pad_left - pad_right
    # Drawn at its own size (not stretched to the card) so labels keep the page's type size.
    parts = [f'<svg viewBox="0 0 {width} {height}" width="{width}" style="max-width:100%;height:auto" role="img" '
             f'aria-label="{esc(title)}">']
    parts.append(f'<line x1="{pad_left}" x2="{pad_left}" y1="4" y2="{height - 4}" stroke="var(--axis)"/>')
    for i, label in enumerate(categories):
        top = 10 + i * row
        short = label if len(label) <= 46 else label[:44] + "…"
        parts.append(f'<text x="{pad_left - 6}" y="{top + row / 2:.1f}" text-anchor="end">{esc(short)}'
                     f'<title>{esc(label)}</title></text>')
        for j, (name, color, vs) in enumerate(series):
            v = vs[i]
            if v is None:
                continue
            w = max(1.0, span * v / x_max)
            y = top + j * 12
            parts.append(f'<rect x="{pad_left + 1}" y="{y}" width="{w:.1f}" height="10" rx="2" fill="{color}">'
                         f'<title>{esc(name)}: {esc(label)} - {v:.{places}f} {unit}</title></rect>')
            parts.append(f'<text x="{pad_left + w + 5:.1f}" y="{y + 9}">{v:.{places}f}</text>')
    parts.append("</svg>")
    return "".join(parts)


def legend(runs):
    if len(runs) < 2:
        return ""
    return '<div class="legend">' + "".join(
        f'<span><i style="background:{COLORS[i]}"></i>{esc(r["label"])}</span>' for i, r in enumerate(runs)) + "</div>"


def html_table(header, rows):
    head = "".join(f"<th>{esc(h)}</th>" for h in header)
    body = "".join("<tr>" + "".join(cell if cell.startswith("<td") else f"<td>{esc(cell)}</td>" for cell in r) + "</tr>"
                   for r in rows)
    return f"<table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table>"


def delta_cell(d, pct, better):
    if d is None:
        return '<td class="muted">-</td>'
    cls = "" if better is None else (' class="good"' if better else ' class="bad"')
    mark = "" if better is None else ("▲ " if d > 0 else "▼ ")
    pct_text = "" if pct is None else f" ({pct:+.2f}%)"
    return f"<td{cls}>{mark}{d:+.3f}{pct_text}</td>"


def gpu_table(runs, comparison, key, title):
    if comparison is not None:
        rows = comparison["gpu_kinds" if key == "kinds" else "gpu_programs"]
        if not rows:
            return ""
        body = [[r["name"], fmt(r["baseline_avg_ms"], 3), fmt(r["candidate_avg_ms"], 3), fmt(r["baseline_peak_ms"], 3),
                 fmt(r["candidate_peak_ms"], 3),
                 delta_cell(r["delta_avg_ms"], r["delta_avg_pct"],
                            None if not r["delta_avg_ms"] else r["delta_avg_ms"] < 0)] for r in rows]
        chart = bar_chart([r["name"] for r in rows],
                          [(runs[0]["label"], COLORS[0], [r["baseline_avg_ms"] for r in rows]),
                           (runs[1]["label"], COLORS[1], [r["candidate_avg_ms"] for r in rows])], title)
        table = html_table(["Name", "Base avg ms", "Cand avg ms", "Base peak ms", "Cand peak ms", "Δ avg"], body)
    else:
        rows = runs[0]["gpu"][key]
        if not rows:
            return ""
        chart = bar_chart([r["name"] for r in rows], [(runs[0]["label"], COLORS[0], [r["avg_ms"] for r in rows])], title)
        table = html_table(["Name", "Avg ms/frame", "Peak ms/frame", "Reports"],
                           [[r["name"], fmt(r["avg_ms"], 3), fmt(r["peak_ms"], 3), str(r["reports"])] for r in rows])
    return f'<h2>{esc(title)}</h2><div class="card">{legend(runs)}{chart}{table}</div>'


def html_report(result):
    comparison = result.get("comparison")
    runs = [result["baseline"], result["candidate"]] if comparison else [result["run"]]
    out = ['<!doctype html><html lang="en"><head><meta charset="utf-8">',
           '<meta name="viewport" content="width=device-width,initial-scale=1">',
           f"<title>VODKA benchmark report</title><style>{STYLE}</style></head><body><main>",
           "<h1>VODKA benchmark report</h1>",
           f'<p class="sub">Generated {esc(result["generated"])} · '
           + " vs ".join(f"{esc(r['label'])}: {len(r['sessions'])} session(s), {fmt(r['measured_minutes'])} min"
                         for r in runs) + "</p>"]

    if comparison:
        bad = comparison["regression"]
        color = "var(--bad)" if bad else "var(--good)"
        text = "✖ Regression beyond the gates" if bad else "✔ No regression beyond the gates"
        out.append(f'<div class="verdict" style="color:{color}">{text}</div>')
        gate_rows = [[g["gate"], fmt(g["baseline"], 2), fmt(g["candidate"], 2), g["limit"],
                      '<td class="muted">no data</td>' if g["passed"] is None else
                      ('<td class="good">✔ pass</td>' if g["passed"] else '<td class="bad">✖ fail</td>')]
                     for g in comparison["gates"]]
        out.append('<div class="card">' + html_table(["Gate", "Baseline", "Candidate", "Limit", "Result"], gate_rows) + "</div>")
        out.append("<h2>Summary</h2>")
        rows = [[m["metric"], fmt(m["baseline"], 2), fmt(m["candidate"], 2), delta_cell(m["delta"], m["delta_pct"], m["better"])]
                for m in comparison["metrics"]]
        out.append('<div class="card">' + html_table(["Metric", runs[0]["label"], runs[1]["label"], "Δ"], rows) + "</div>")
    else:
        out.append("<h2>Summary</h2>")
        rows = [[label, fmt(lookup(runs[0], path), 2)] for path, label, _ in METRICS]
        out.append('<div class="card">' + html_table(["Metric", runs[0]["label"]], rows) + "</div>")

    labels = [f"p{p:g}" if p < 100 else "max" for p in PERCENTILE_POINTS]
    pct_series = [(r["label"], COLORS[i], [r["frame_time_ms"][f"p{p:g}"] for p in PERCENTILE_POINTS])
                  for i, r in enumerate(runs)]
    charts = [f'<div class="card"><b>Frame time by percentile</b>{legend(runs)}'
              f'{line_chart(pct_series, labels, "Frame time by percentile")}</div>']
    if any(r["timeline"] for r in runs):
        longest = max((r["timeline"][-1]["t_s"] for r in runs if r["timeline"]), default=1.0) or 1.0
        # One polyline per run over its own measured time, on a shared x scale.
        svg_series = [
            (r["label"], COLORS[i], [w["p99"] for w in r["timeline"]], [w["t_s"] / longest for w in r["timeline"]],
             [f"{w['t_s'] / 60:.1f} min" for w in r["timeline"]])
            for i, r in enumerate(runs)
        ]
        charts.append(f'<div class="card"><b>p99 frame time per 5-second window</b>{legend(runs)}'
                      f'{timeline_chart(svg_series, longest)}</div>')
    out.append('<h2>Frame pacing</h2><div class="grid2">' + "".join(charts) + "</div>")

    buckets = list(runs[0]["hitches"]["buckets"])
    hitch_chart = bar_chart(buckets, [(r["label"], COLORS[i], [float(r["hitches"]["buckets"][b]["count"]) for b in buckets])
                                      for i, r in enumerate(runs)], "Hitch counts", unit="", places=0)
    hitch_rows = [[b] + [f"{r['hitches']['buckets'][b]['count']} ({fmt(r['hitches']['buckets'][b]['per_minute'], 2)}/min)"
                         for r in runs] + [runs[0]["hitches"]["buckets"][b]["source"]] for b in buckets]
    for key in ("copies_ms", "copies_mb", "copyback_ms", "copyback_mb", "pso_wait_ms"):
        hitch_rows.append([f"{key} during hitches (total / max)"]
                          + [f"{fmt(r['hitches']['during_hitches'][key]['total'], 1)} / "
                             f"{fmt(r['hitches']['during_hitches'][key]['max'], 1)}" for r in runs] + ["hitch lines"])
    out.append('<h2>Hitches</h2><div class="card">' + legend(runs) + hitch_chart
               + html_table(["Bucket"] + [r["label"] for r in runs] + ["Source"], hitch_rows) + "</div>")

    other = []
    reasons = sorted({k for r in runs for k in r["frame_generation_pauses"]["by_reason"]})
    for reason in reasons:
        other.append([f"FG paused: {reason}"] + [str(r["frame_generation_pauses"]["by_reason"].get(reason, 0)) for r in runs])
    other.append(["FG paused: total"] + [str(r["frame_generation_pauses"]["total"]) for r in runs])
    for key, label in (("count", "PSO stalls >=50 ms"), (f"over_{PSO_SLOW_MS}ms", f"PSO stalls >{PSO_SLOW_MS} ms"),
                       ("max_ms", "Longest PSO stall (ms)"), ("total_ms", "PSO stall total (ms)"),
                       ("still_waiting_warnings", "PSO waits over 60 s"), ("slow_submissions", "Submissions over 250 ms")):
        other.append([label] + [fmt(r["pso_stalls"][key], 1) for r in runs])
    for key, label in (("peak_card_mb", "Peak VRAM (MB)"), ("budget_mb_at_peak", "Budget at peak (MB)"),
                       ("peak_budget_pct", "Peak VRAM (% of budget)")):
        other.append([label] + [fmt(r["vram"][key], 1) for r in runs])
    out.append('<h2>Frame generation, pipelines and memory</h2><div class="card">'
               + html_table(["Measure"] + [r["label"] for r in runs], other) + "</div>")

    out.append(gpu_table(runs, comparison, "kinds", f"GPU time by kind of work (top {TOP_SHADERS}, LARP_CARD_TIMES)"))
    out.append(gpu_table(runs, comparison, "programs", f"Draws by last-stage program (top {TOP_SHADERS})"))

    session_rows = [[s["path"], r["label"], str(s["frame_lines"]), str(s["interval_windows"]), fmt(s["median_fps"]),
                     fmt(s["p99_ms"]), str(s["hitch_lines"])] for r in runs for s in r["sessions"]]
    out.append('<h2>Sessions</h2><div class="card">'
               + html_table(["File", "Side", "Frame lines", "Windows", "Median FPS", "p99 ms", "Hitch lines"], session_rows)
               + '</div><p class="sub">Frame-time percentiles are rebuilt from the 5-second present-interval lines; '
                 "counts marked as estimated come from that rebuild. GPU tables need LARP_CARD_TIMES=1, which itself "
                 "costs frame rate: keep it out of frame-time runs.</p></main></body></html>")
    return "".join(out)


def timeline_chart(series, longest):
    width, height, pad = 560, 260, (16, 16, 34, 52)
    values = [v for s in series for v in s[2]]
    y_max = nice_max(max(values, default=1.0))
    span = width - pad[1] - pad[3]
    parts = [f'<svg viewBox="0 0 {width} {height}" width="100%" role="img" aria-label="p99 frame time over time">']
    parts += axis_frame(width, height, pad, y_max, "ms")
    for i in range(5):
        x = pad[3] + span * i / 4
        parts.append(f'<text x="{x:.1f}" y="{height - pad[2] + 16}" text-anchor="middle">{longest * i / 4 / 60:.1f} min</text>')
    for name, color, ys, xs, tips in series:
        pts = [(pad[3] + span * x, height - pad[2] - (height - pad[0] - pad[2]) * y / y_max) for x, y in zip(xs, ys)]
        if len(pts) > 1:
            parts.append(f'<polyline points="{" ".join(f"{x:.1f},{y:.1f}" for x, y in pts)}" fill="none" '
                         f'stroke="{color}" stroke-width="2" stroke-linejoin="round"/>')
        for (x, y), v, tip in zip(pts, ys, tips):
            parts.append(f'<circle class="hit" cx="{x:.1f}" cy="{y:.1f}" r="6" fill="transparent">'
                         f'<title>{esc(name)}: {esc(tip)} - p99 {v:.1f} ms</title></circle>')
    parts.append("</svg>")
    return "".join(parts)


# ---------------------------------------------------------------- command line


def build_result(args):
    start_after = re.compile(args.start_after) if args.start_after else None
    load = lambda paths: load_sessions(paths, args.skip_seconds, start_after)  # noqa: E731
    result = {"generated": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%SZ"),
              "settings": {"skip_seconds": args.skip_seconds, "start_after": args.start_after,
                           "hitch_threshold_ms": args.hitch_threshold_ms}}
    if args.logs:
        result["run"] = summarize(load(args.logs), args.label or "run", args.hitch_threshold_ms)
        return result
    base = summarize(load(args.baseline), args.baseline_label, args.hitch_threshold_ms)
    cand = summarize(load(args.candidate), args.candidate_label, args.hitch_threshold_ms)
    result["baseline"], result["candidate"] = base, cand
    result["comparison"] = compare(base, cand, args)
    return result


def parser():
    p = argparse.ArgumentParser(
        description=__doc__.split("\n\n")[0],
        epilog="Single run: bench_parse.py LOG... | A/B: bench_parse.py --baseline DIR --candidate DIR "
               "[--fail-on-regression]. Directories contribute their *.log and *.txt files.")
    p.add_argument("logs", nargs="*", help="log files or directories of one run (single-run summary)")
    p.add_argument("--baseline", nargs="+", metavar="LOG", help="baseline logs or directories")
    p.add_argument("--candidate", nargs="+", metavar="LOG", help="candidate logs or directories")
    p.add_argument("--label", help="name of a single run")
    p.add_argument("--baseline-label", default="baseline")
    p.add_argument("--candidate-label", default="candidate")
    p.add_argument("--json", metavar="PATH", help="write JSON here ('-' for stdout)")
    p.add_argument("--html", metavar="PATH", help="write a self-contained HTML report here")
    p.add_argument("--skip-seconds", type=float, default=0.0,
                   help="drop this much presented time at the start of each session (warm-up)")
    p.add_argument("--start-after", metavar="REGEX", help="measure only after the first line matching this")
    p.add_argument("--hitch-threshold-ms", type=float, default=DEFAULT_HITCH_THRESHOLD_MS,
                   help="LARP_HITCH_MS of the runs (default 65): hitch buckets at or above it are exact")
    p.add_argument("--fail-on-regression", action="store_true", help="exit 1 when a gate fails")
    p.add_argument("--max-fps-drop-pct", type=float, default=2.0, help="median FPS gate (default 2)")
    p.add_argument("--max-low-drop-pct", type=float, default=5.0, help="1%% low FPS gate (default 5)")
    p.add_argument("--max-low01-drop-pct", type=float, help="0.1%% low FPS gate (off by default)")
    p.add_argument("--max-p99-increase-pct", type=float, help="p99 frame time gate (off by default)")
    p.add_argument("--max-hitch-increase", type=float, default=0.0,
                   help="allowed rise in >65 ms hitches, scaled to the baseline's length (default 0)")
    return p


def main(argv=None):
    p = parser()
    args = p.parse_args(argv)
    if bool(args.baseline) != bool(args.candidate):
        p.error("--baseline and --candidate go together")
    if bool(args.logs) == bool(args.baseline):
        p.error("give either log paths for one run, or --baseline and --candidate")
    if args.skip_seconds < 0:
        p.error("--skip-seconds must not be negative")
    try:
        if args.start_after:
            re.compile(args.start_after)
        result = build_result(args)
    except (OSError, ValueError, re.error) as error:
        p.error(str(error))
    report = json.dumps(result, indent=2, allow_nan=False)
    try:
        if args.json and args.json != "-":
            Path(args.json).write_text(report + "\n", encoding="utf-8")
        if args.html:
            Path(args.html).write_text(html_report(result), encoding="utf-8")
    except OSError as error:
        p.error(str(error))
    if args.json == "-":
        print(report)
    else:
        print(text_report(result))
    if args.fail_on_regression and result.get("comparison", {}).get("regression"):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
