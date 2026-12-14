"""Synthetic VODKA log tests for bench_parse.py. Run from the checkout:

    python -B -m unittest discover -s scripts/tests -p "test_bench_parse.py" -v
"""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import bench_parse  # noqa: E402

ESC = "\x1b"
STAMP = "2026-12-14T10:{m:02d}:{s:02d}.123456Z"
GPU_TARGET = f"{ESC}[2m"  # tracing's dimmed target when colours are on


def ts(second):
    return STAMP.format(m=second // 60 % 60, s=second % 60)


def info(second, target, message):
    return f"{ts(second)}  INFO {target}: {message}"


def window_line(second, frames, p50, p95, p99, longest, shortest=None):
    shortest = p50 * 0.9 if shortest is None else shortest
    total_us = int(frames * p50 * 1000)
    return info(second, "larp_gpu::host",
                f"times between presents over {frames} frames: shortest {shortest:.1f} ms, median {p50:.1f}, 95th "
                f"percentile {p95:.1f}, 99th {p99:.1f}, longest {longest:.1f}; change from one to the next: median "
                f"0.4 ms, 95th percentile 2.1, largest {longest - p50:.1f}; total interval {total_us} us")


def frame_line(second, fps, cpu=3.2, gpu=8.1, draws=4210, copy_ms=0.6, back_ms=0.1):
    return info(second, "larp_gpu::host",
                f"{fps:.1f} fps, {1000 / fps:.1f} ms/frame ({cpu:.1f} ms preparing: copies {copy_ms:.1f} ms 1.2 MB; "
                f"{gpu:.1f} ms on the GPU; {back_ms:.1f} ms copying back 0.3 MB), {draws} draws/frame; dropped per "
                f"frame: 0 without a host pipeline (3 being made), 12 indirect executions")


def hitch_line(second, dt_ms, copies_ms=4.0, copyback_ms=1.5, pso_wait_ms=0.0):
    return (f"{ts(second)}  WARN larp_gpu::host: hitch: frame interval exceeded threshold dt_ms={dt_ms:.1f} "
            f"present_ms=0.4 dlssfg_ms=0.0 prep_ms=6.1 pre_prep_ms=0.2 gpu_wait_ms=11.0 thin_wait_ms=0.0 "
            f"reflex_ms=0.0 frame_wait_ms=0.3 heapfeed_ms=0.1 pso_wait_ms={pso_wait_ms:.1f} copies_ms={copies_ms:.1f} "
            f"copies_mb=2.50 copyback_ms={copyback_ms:.1f} copyback_mb=0.75 draws=5012 making=2")


def card_times_line(second, scale=1.0):
    kinds = [
        ("draws: vertex 0123456789abcdef + pixel fedcba9876543210", 2.5),
        ("compute 1111222233334444 (compute queue)", 1.25),
        ("draws: vertex 0123456789abcdef + pixel aaaabbbbccccdddd", 0.75),
        ("between lists", 0.4),
    ]
    heaviest = "; ".join(f"{name} {ms * scale:.3f} (12.0, {ms * scale * 0.2:.3f})" for name, ms in kinds)
    draws = "; ".join(f"{name} {ms * scale:.3f}" for name, ms in (
        ("pixel fedcba9876543210", 2.5), ("pixel aaaabbbbccccdddd", 0.75), ("Sky [pixel 9999888877776666]", 0.5)))
    return info(second, "larp_gpu::cardzones",
                f"the card's time by what ran (LARP_CARD_TIMES), per frame over 300 frames: graphics queue "
                f"{4.0 * scale:.2f} ms in 812 kinds, compute queue {1.25 * scale:.2f} ms in 40 kinds, 0.0 marks not "
                f"taken (list full); the heaviest as ms a frame (stretches a frame, the longest stretch in ms): "
                f"{heaviest}; the draws of all pipelines by their last stage's program (the pixel program where there "
                f"is one), the heaviest thirty of 512 as ms a frame: {draws}")


def session(fps=60.0, windows=6, p99=22.0, longest=40.0, hitches=(), fg=(), pso=(), card_mb=7400, card=None,
            launcher=False, colour=False):
    """One synthetic session: noise before the world, then 5-second reports."""
    lines = [info(0, "larp", "build: VODKA-BUILD-ID:aaaaaaaaaaaa-20261214000000;"),
             info(1, "larp_gpu::pipeline", "pipelines: warm-up done")]
    second = 5
    p50 = 1000 / fps
    for w in range(windows):
        lines.append(window_line(second, int(fps * 5), p50, p50 * 1.2, p99, longest))
        lines.append(frame_line(second, fps))
        if card is not None:
            lines.append(card_times_line(second, card))
        second += 5
    for i, dt in enumerate(hitches):
        lines.append(hitch_line(second + i, dt))
    for reason in fg:
        lines.append(info(second, "larp_gpu::dlssfg", f"DLSS frame generation: paused for frame reason=\"{reason}\""))
    for ms, kind in pso:
        lines.append(info(second, "larp_gpu::pipeline::make",
                          f"pipeline: stall on draw/dispatch ms={ms} kind={kind} rts=1 made_here=false frame=812 "
                          f"being_made=3 shaders=[\"vs 0123456789abcdef\", \"ps fedcba9876543210\"]"))
    lines.append(info(second, "larp_gpu::cardmem",
                      f"card memory summary pools=\"Textures 3100, Buffers 900\" free_in_layer_heaps_mb=210 "
                      f"card_mb={card_mb} budget_mb=14800 target_mb=13300 budget_samples=900 over_target_samples=0"))
    lines.append(info(second, "larp_gpu::cardmem",
                      "card memory summary pools=\"Textures 3000\" card_mb=6100 budget_mb=14800 target_mb=13300"))
    if colour:
        lines = [line.replace(" INFO ", f" {ESC}[32m INFO{ESC}[0m ").replace("larp_gpu::", f"{GPU_TARGET}larp_gpu::")
                 .replace(": ", f"{ESC}[0m: ", 1) for line in lines]
    if launcher:
        lines = [f"[stderr] {line}" for line in lines]
    return "\n".join(lines) + "\n"


class Workdir:
    def __enter__(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        return self

    def __exit__(self, *exc):
        self.temp.cleanup()

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path


def run_cli(argv):
    out, err = io.StringIO(), io.StringIO()
    with redirect_stdout(out), redirect_stderr(err):
        try:
            code = bench_parse.main(argv)
        except SystemExit as exit_:
            code = exit_.code
    return code, out.getvalue(), err.getvalue()


def summary_of(text, **kwargs):
    parsed = bench_parse.parse_session("synthetic.log", io.StringIO(text), **kwargs)
    return bench_parse.summarize([parsed], "run")


class ParsingTests(unittest.TestCase):
    def test_single_run_metrics(self):
        result = summary_of(session(fps=60.0, hitches=(70.2, 120.5, 40.0), fg=("no_inputs", "no_inputs", "plain"),
                                    pso=((55, "graphics_depth"), (140, "compute")), card=1.0))
        self.assertEqual(result["fps"]["median"], 60.0)
        self.assertEqual(result["frame_time_ms"]["frames"], 6 * 300)
        self.assertAlmostEqual(result["frame_time_ms"]["p50"], 16.7, delta=0.05)  # the line's one decimal
        self.assertEqual(result["frame_time_ms"]["window_p99_mean"], 22.0)
        self.assertEqual(result["fps"]["low_1pct"], 45.455)
        self.assertEqual(result["frame_time_ms"]["p100"], 40.0)
        self.assertAlmostEqual(result["fps"]["mean"], 60.0, places=1)
        self.assertEqual(result["measured_minutes"], 0.5)
        self.assertEqual(result["cpu_prep_ms"]["median"], 3.2)
        self.assertEqual(result["draws_per_frame"]["median"], 4210)
        buckets = result["hitches"]["buckets"]
        self.assertEqual(buckets[">65ms"]["count"], 2)
        self.assertEqual(buckets[">100ms"]["count"], 1)
        self.assertEqual(buckets[">65ms"]["source"], "hitch lines")
        self.assertEqual(buckets[">33ms"]["source"], "estimated from interval lines")
        self.assertEqual(result["hitches"]["max_ms"], 120.5)
        self.assertEqual(result["hitches"]["during_hitches"]["copies_ms"], {"total": 12.0, "max": 4.0})
        self.assertEqual(result["hitches"]["during_hitches"]["copyback_mb"], {"total": 2.25, "max": 0.75})
        self.assertEqual(result["frame_generation_pauses"], {"total": 3, "by_reason": {"no_inputs": 2, "plain": 1}})
        self.assertEqual(result["vram"]["peak_card_mb"], 7400)
        self.assertEqual(result["vram"]["peak_budget_pct"], 50.0)
        stalls = result["pso_stalls"]
        self.assertEqual((stalls["count"], stalls["over_100ms"], stalls["max_ms"]), (2, 1, 140))
        self.assertEqual(stalls["by_kind"], {"compute": 1, "graphics_depth": 1})
        self.assertEqual(result["gpu"]["reports"], 6)
        self.assertEqual(result["gpu"]["graphics_queue_ms"]["mean"], 4.0)

    def test_launcher_prefix_and_ansi_colours_parse_the_same(self):
        plain = summary_of(session(hitches=(80.0,), fg=("no_camera",)))
        for variant in (session(hitches=(80.0,), fg=("no_camera",), launcher=True),
                        session(hitches=(80.0,), fg=("no_camera",), colour=True, launcher=True)):
            other = summary_of(variant)
            for key in ("fps", "frame_time_ms", "hitches", "frame_generation_pauses", "vram"):
                self.assertEqual(other[key], plain[key], key)

    def test_lines_inside_spans_parse(self):
        spanned = session(hitches=(80.0,), fg=("plain",)).replace(
            " larp_gpu::", " present{frame=812}:submit: larp_gpu::")
        self.assertIn("present{frame=812}", spanned)
        plain = summary_of(session(hitches=(80.0,), fg=("plain",)))
        other = summary_of(spanned)
        for key in ("fps", "hitches", "frame_generation_pauses", "vram"):
            self.assertEqual(other[key], plain[key], key)

    def test_window_expansion_keeps_exact_quantiles(self):
        window = {"frames": 101, "min": 10.0, "p50": 16.0, "p95": 20.0, "p99": 30.0, "max": 90.0}
        times = bench_parse.expand_window(window)
        self.assertEqual(len(times), 101)
        self.assertEqual((times[0], times[50], times[95], times[99], times[100]), (10.0, 16.0, 20.0, 30.0, 90.0))
        self.assertEqual(times, sorted(times))
        self.assertEqual(bench_parse.expand_window({**window, "frames": 1}), [90.0])

    def test_skip_seconds_and_start_after_drop_warm_up(self):
        text = session(windows=6)
        skipped = summary_of(text, skip_seconds=12.0)
        self.assertEqual(len(skipped["timeline"]), 4)  # windows end at 5, 10, 15 ...; first two dropped
        self.assertEqual(skipped["fps"]["samples"], 4)
        gated = summary_of(text, start_after=__import__("re").compile("warm-up done"))
        self.assertEqual(gated["fps"]["samples"], 6)
        with self.assertRaises(ValueError):
            summary_of(text, start_after=__import__("re").compile("never logged"))

    def test_lower_hitch_threshold_is_read_from_the_hitch_lines(self):
        # LARP_HITCH_MS=30: every bucket is an exact count of hitch lines.
        result = summary_of(session(hitches=(30.0, 34.0, 51.0, 66.0)))
        self.assertEqual(result["hitches"]["log_threshold_ms"], 30.0)
        buckets = result["hitches"]["buckets"]
        self.assertEqual([buckets[k]["count"] for k in (">33ms", ">50ms", ">65ms", ">100ms")], [3, 2, 1, 0])
        self.assertTrue(all(b["source"] == "hitch lines" for b in buckets.values()))
        # A threshold between buckets leaves the bucket below it an estimate.
        result = summary_of(session(hitches=(34.0, 66.0)))
        self.assertEqual(result["hitches"]["buckets"][">33ms"]["source"], "estimated from interval lines")
        self.assertEqual(result["hitches"]["buckets"][">50ms"]["count"], 1)

    def test_top_shader_ranking(self):
        gpu = summary_of(session(card=1.0))["gpu"]
        self.assertEqual([r["name"] for r in gpu["kinds"]], [
            "draws: vertex 0123456789abcdef + pixel fedcba9876543210",
            "compute 1111222233334444 (compute queue)",
            "draws: vertex 0123456789abcdef + pixel aaaabbbbccccdddd",
        ])
        self.assertEqual([r["name"] for r in gpu["queue_gaps"]], ["between lists"])
        self.assertEqual(gpu["kinds"][0]["avg_ms"], 2.5)
        self.assertEqual(gpu["kinds"][0]["longest_stretch_ms"], 0.5)
        self.assertEqual(gpu["programs"][2]["name"], "Sky [pixel 9999888877776666]")
        many = "; ".join(f"pixel {i:016x} {i / 10:.3f}" for i in range(1, 31))
        line = card_times_line(5).split("as ms a frame: ")[0] + "as ms a frame: " + many
        ranked = bench_parse.gpu_summary([bench_parse.parse_card_times(bench_parse.CARD_TIMES.search(line))])
        self.assertEqual(len(ranked["programs"]), bench_parse.TOP_SHADERS)
        self.assertEqual(ranked["programs"][0]["avg_ms"], 3.0)

    def test_empty_log_is_an_error(self):
        with self.assertRaisesRegex(ValueError, "no frame or present-interval lines"):
            summary_of(info(0, "larp", "build: dev"))


class ComparisonTests(unittest.TestCase):
    def ab(self, base_text, cand_text, *extra):
        with Workdir() as work:
            base = work.write("base/run1.log", base_text)
            cand = work.write("cand/run1.log", cand_text)
            out = work.root / "report.json"
            code, stdout, stderr = run_cli(["--baseline", str(base.parent), "--candidate", str(cand.parent),
                                            "--json", str(out), *extra])
            return code, json.loads(out.read_text(encoding="utf-8")) if out.exists() else None, stdout, stderr

    def metric(self, comparison, key):
        return next(m for m in comparison["metrics"] if m["key"] == key)

    def test_delta_math(self):
        code, result, stdout, _ = self.ab(session(fps=60.0, p99=25.0, card=1.0),
                                          session(fps=66.0, p99=20.0, card=0.8))
        self.assertEqual(code, 0)
        comparison = result["comparison"]
        fps = self.metric(comparison, "fps.median")
        self.assertEqual((fps["baseline"], fps["candidate"], fps["delta"], fps["delta_pct"], fps["better"]),
                         (60.0, 66.0, 6.0, 10.0, True))
        p99 = self.metric(comparison, "frame_time_ms.window_p99_mean")
        self.assertEqual((p99["delta"], p99["delta_pct"], p99["better"]), (-5.0, -20.0, True))
        top = comparison["gpu_kinds"][0]
        self.assertEqual((top["baseline_avg_ms"], top["candidate_avg_ms"], top["delta_avg_ms"], top["delta_avg_pct"]),
                         (2.5, 2.0, -0.5, -20.0))
        self.assertFalse(comparison["regression"])
        self.assertIn("no regression", stdout)

    def test_shader_only_on_one_side(self):
        base = bench_parse.summarize([bench_parse.parse_session("a", io.StringIO(session(card=1.0)))], "a")
        cand = bench_parse.summarize([bench_parse.parse_session("b", io.StringIO(
            session(card=1.0).replace("pixel aaaabbbbccccdddd", "pixel 5555666677778888")))], "b")
        args = bench_parse.parser().parse_args(["--baseline", "x", "--candidate", "y"])
        rows = {r["name"]: r for r in bench_parse.compare(base, cand, args)["gpu_programs"]}
        self.assertIsNone(rows["pixel aaaabbbbccccdddd"]["candidate_avg_ms"])
        self.assertIsNone(rows["pixel 5555666677778888"]["delta_avg_ms"])

    def test_gate_fails_on_median_fps_drop(self):
        code, result, stdout, _ = self.ab(session(fps=60.0), session(fps=58.0), "--fail-on-regression")
        self.assertEqual(code, 1)
        gate = next(g for g in result["comparison"]["gates"] if g["gate"] == "median_fps")
        self.assertFalse(gate["passed"])
        self.assertIn("REGRESSION", stdout)

    def test_gate_passes_within_threshold(self):
        code, result, _, _ = self.ab(session(fps=60.0), session(fps=59.0), "--fail-on-regression")
        self.assertEqual(code, 0)
        self.assertEqual([g["passed"] for g in result["comparison"]["gates"]], [True, True, True])

    def test_gate_fails_on_one_percent_low_and_hitches(self):
        code, result, _, _ = self.ab(session(p99=20.0), session(p99=22.0), "--fail-on-regression")
        self.assertEqual(code, 1)
        self.assertFalse(next(g for g in result["comparison"]["gates"] if g["gate"] == "low_1pct_fps")["passed"])
        code, result, _, _ = self.ab(session(hitches=(70.0,)), session(hitches=(70.0, 90.0)), "--fail-on-regression")
        self.assertEqual(code, 1)
        hitch = next(g for g in result["comparison"]["gates"] if g["gate"] == "hitches_over_65ms")
        self.assertEqual((hitch["baseline"], hitch["candidate"], hitch["passed"]), (1, 2, False))
        code, _, _, _ = self.ab(session(hitches=(70.0,)), session(hitches=(70.0, 90.0)),
                                "--fail-on-regression", "--max-hitch-increase", "1")
        self.assertEqual(code, 0)

    def test_hitch_gate_scales_to_run_length(self):
        # The candidate ran twice as long with twice the hitches: the same rate.
        code, result, _, _ = self.ab(session(windows=6, hitches=(70.0,)),
                                     session(windows=12, hitches=(70.0, 80.0)), "--fail-on-regression")
        self.assertEqual(code, 0)
        hitch = next(g for g in result["comparison"]["gates"] if g["gate"] == "hitches_over_65ms")
        self.assertEqual(hitch["candidate_scaled_to_baseline_time"], 1.0)

    def test_regression_without_flag_exits_zero(self):
        code, result, _, _ = self.ab(session(fps=60.0), session(fps=50.0))
        self.assertEqual(code, 0)
        self.assertTrue(result["comparison"]["regression"])

    def test_optional_gates(self):
        code, result, _, _ = self.ab(session(p99=20.0, longest=40.0), session(p99=20.5, longest=60.0),
                                     "--fail-on-regression", "--max-low-drop-pct", "10",
                                     "--max-p99-increase-pct", "1", "--max-low01-drop-pct", "50")
        self.assertEqual(code, 1)
        gates = {g["gate"]: g["passed"] for g in result["comparison"]["gates"]}
        self.assertEqual(gates["p99_frame_time"], False)
        self.assertIn("low_0_1pct_fps", gates)

    def test_sessions_pool_across_files(self):
        with Workdir() as work:
            work.write("base/a.log", session(fps=60.0))
            work.write("base/b.txt", session(fps=62.0))
            work.write("base/ignored.json", "{}")
            sessions = bench_parse.load_sessions([work.root / "base"])
        self.assertEqual(len(sessions), 2)
        result = bench_parse.summarize(sessions, "base")
        self.assertEqual(result["fps"]["median"], 61.0)
        self.assertEqual(result["frame_time_ms"]["frames"], 6 * 300 + 6 * 310)


class OutputTests(unittest.TestCase):
    def test_html_report_is_self_contained(self):
        with Workdir() as work:
            base = work.write("base.log", session(fps=60.0, hitches=(70.0,), fg=("plain",), card=1.0))
            cand = work.write("cand.log", session(fps=61.0, hitches=(75.0,), card=0.9))
            page = work.root / "report.html"
            code, _, _ = run_cli(["--baseline", str(base), "--candidate", str(cand), "--html", str(page),
                                  "--baseline-label", "main <a>", "--candidate-label", "branch"])
            text = page.read_text(encoding="utf-8")
        self.assertEqual(code, 0)
        self.assertTrue(text.startswith("<!doctype html>"))
        self.assertIn("<svg", text)
        self.assertIn("No regression", text)
        self.assertIn("main &lt;a&gt;", text)
        self.assertNotIn("main <a>", text)
        self.assertIn("pixel fedcba9876543210", text)
        self.assertIn("FG paused: plain", text)
        for external in ("<script", "src=", "href=", "@import", "url("):
            self.assertNotIn(external, text)

    def test_single_run_html_and_json_stdout(self):
        with Workdir() as work:
            log = work.write("run.log", session(card=1.0))
            page = work.root / "single.html"
            code, stdout, _ = run_cli([str(log), "--json", "-", "--html", str(page), "--label", "city"])
            self.assertEqual(code, 0)
            result = json.loads(stdout)
            self.assertEqual(result["run"]["label"], "city")
            self.assertIn("Draws by last-stage program", page.read_text(encoding="utf-8"))

    def test_regression_verdict_in_html(self):
        with Workdir() as work:
            base = work.write("b.log", session(fps=60.0))
            cand = work.write("c.log", session(fps=50.0))
            page = work.root / "r.html"
            code, _, _ = run_cli(["--baseline", str(base), "--candidate", str(cand), "--html", str(page),
                                  "--fail-on-regression"])
            self.assertEqual(code, 1)
            self.assertIn("Regression beyond the gates", page.read_text(encoding="utf-8"))

    def test_usage_errors_exit_two(self):
        self.assertEqual(run_cli([])[0], 2)
        self.assertEqual(run_cli(["--baseline", "x"])[0], 2)
        self.assertEqual(run_cli(["missing-file.log"])[0], 2)
        with Workdir() as work:
            log = work.write("a.log", session())
            self.assertEqual(run_cli([str(log), "--baseline", str(log), "--candidate", str(log)])[0], 2)
            self.assertEqual(run_cli([str(log), "--start-after", "("])[0], 2)
            empty = work.write("empty.log", "nothing here\n")
            code, _, err = run_cli([str(empty)])
            self.assertEqual(code, 2)
            self.assertIn("no frame or present-interval lines", err)


if __name__ == "__main__":
    unittest.main()
