"""Synthetic VODKA runtime and launcher logs. No GPU or game required."""

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import frame_stats as stats


def report(frames=100, us=5_000_000):
    return (
        f"[stderr] 2026-12-16T01:38:18.642736Z  INFO larp_gpu::host: times between presents over {frames} frames: "
        "shortest 36.5 ms, median 48.8, 95th percentile 54.2, 99th 55.0, longest 56.3; "
        f"change from one to the next: median 1.3 ms, 95th percentile 4.2, largest 8.0; total interval {us} us"
    )


class FrameStats(unittest.TestCase):
    def test_weight_by_actual_duration_and_ignore_last_second(self):
        lines = [report(), "55.0 fps, 18.2 ms/frame", report(200, 3_000_000)]
        result = stats.summary(list(stats.windows(lines)))
        self.assertEqual(result["frames"], 300)
        self.assertEqual(result["duration_us"], 8_000_000)
        self.assertEqual(result["present_fps"], 37.5)
        self.assertAlmostEqual(result["mean_interval_ms"], 1000 / 37.5)

    def test_no_invented_rates_for_partial_or_invalid_windows(self):
        with self.assertRaisesRegex(ValueError, "no complete"):
            stats.summary(list(stats.windows(["60 fps", report()[:-4]])))
        for line in (report(0), report(us=0), report(2**64)):
            with self.assertRaisesRegex(ValueError, "invalid"):
                list(stats.windows([line]))

    def test_cli_reads_launcher_noise_and_emits_only_metrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "launcher.log"
            path.write_bytes(b"\xef\xbb\xbfprivate \xff\r\n" + report().encode())
            out = io.StringIO()
            with redirect_stdout(out):
                stats.main([str(path)])
            self.assertEqual(json.loads(out.getvalue())["present_fps"], 20)
            self.assertNotIn("private", out.getvalue())

    def test_restarts_of_same_build_remain_independent(self):
        start = 'INFO vodka: vodka build version="0.7.6" build="VODKA-BUILD-ID:0f331e0875b1-20261216010048;"'
        lines = [start, report(), start, "no frames", start, report(50)]
        with self.assertRaisesRegex(ValueError, "multiple runs"):
            stats.select(lines)
        result = stats.select(lines, list_runs=True)
        self.assertEqual([r["present_fps"] for r in result], [20, 10])
        self.assertEqual(result[1]["build"], "0f331e0875b1")
        self.assertEqual(stats.select(lines, run=2), result[1])
        for bad in (0, -1, 3):
            with self.assertRaisesRegex(ValueError, "between"):
                stats.select(lines, run=bad)

    def test_headerless_fragment_never_inherits_a_later_build(self):
        lines = [report(), 'vodka build version="local" build="private"', report(80)]
        runs = stats.select(lines, list_runs=True)
        self.assertEqual([r["build"] for r in runs], [None, None])
        self.assertNotIn("private", json.dumps(runs))

    def test_older_build_headers_and_launcher_only_restarts(self):
        old = 'INFO vodka: vodka build build="VODKA-BUILD-ID:ad61e45734ef-20261212201213;"'
        lines = ["[launcher] Play • example", old, report(), old, report(90),
                 "[launcher] Play finished", "[launcher] Play • example", report(110)]
        runs = stats.select(lines, list_runs=True)
        self.assertEqual([r["frames"] for r in runs], [100, 90, 110])
        self.assertEqual([r["build"] for r in runs], ["ad61e45734ef", "ad61e45734ef", None])

    def test_exact_hitch_rate_uses_only_complete_windows(self):
        warning = "WARN hitch: frame interval exceeded threshold dt_ms=90.0"
        lines = [report() + "; hitches 2 at threshold 65000 us", warning,
                 report() + "; hitches 1 at threshold 65000 us", warning]
        r = stats.select(lines)
        self.assertEqual(r["logged_warnings"], 1)
        self.assertEqual(r["hitches"], 3)
        self.assertEqual(r["hitches_per_minute"], 18)

    def test_disabled_missing_and_zero_are_distinct(self):
        legacy = stats.select([report()])
        disabled = stats.select([report() + "; hitches 0 at threshold 0 us"])
        smooth = stats.select([report() + "; hitches 0 at threshold 65000 us"])
        self.assertIsNone(legacy["threshold_us"])
        self.assertIsNone(legacy["hitches_per_minute"])
        self.assertEqual(disabled["threshold_us"], 0)
        self.assertIsNone(disabled["hitches_per_minute"])
        self.assertEqual(smooth["hitches_per_minute"], 0)

    def test_refuse_impossible_or_mixed_thresholds(self):
        for suffix in ("1 at threshold 0 us", "101 at threshold 1 us", "5 at thr"):
            with self.assertRaises(ValueError):
                stats.select([report() + "; hitches " + suffix])
        with self.assertRaisesRegex(ValueError, "changed"):
            stats.select([report() + f"; hitches 0 at threshold {n} us" for n in (1000, 2000)])

    def test_wait_counters_can_overlap_and_have_different_sample_counts(self):
        warn = "WARN larp_gpu::host: hitch: frame interval exceeded threshold "
        r = stats.select([
            warn + "dt_ms=80.0 prep_ms=15.0 pre_prep_ms=2.0 thin_wait_ms=60.0 gpu_wait_ms=55.0",
            warn + "dt_ms=120.0 thin_wait_ms=0.0 gpu_wait_ms=na private_ms=10.0",
            report(), warn + "dt_ms=999.0",
        ])
        self.assertEqual(r["logged_warnings"], 2)
        t = r["warning_timings"]
        self.assertEqual(t["dt_ms"], {"samples": 2, "median": 100, "max": 120})
        self.assertEqual(t["thin_wait_ms"]["median"], 30)
        self.assertEqual(t["gpu_wait_ms"], {"samples": 1, "median": 55, "max": 55})
        self.assertEqual(t["prep_ms"]["max"], 15)
        self.assertNotIn("private_ms", t)

    def test_partial_warning_and_restart_do_not_pollute_the_next_run(self):
        warn = "hitch: frame interval exceeded threshold dt_ms=90.3oops thin_wait_ms=1."
        r = stats.select([warn, report(), warn, 'vodka build version="0.7.6"', report()], list_runs=True)
        self.assertEqual(r[0]["logged_warnings"], 1)
        self.assertEqual(r[0]["warning_timings"], {})
        self.assertEqual(r[1]["logged_warnings"], 0)

    def test_select_whole_windows_with_their_own_warnings_and_absolute_peak_position(self):
        warn = "hitch: frame interval exceeded threshold dt_ms="
        lines = [warn + "800", report(10), warn + "99", report(),
                 report().replace("longest 56.3", "longest 150.7"), report(10)]
        r = stats.select(lines, start=2, count=2)
        self.assertEqual((r["first_window"], r["last_window"], r["frames"]), (2, 3, 200))
        self.assertEqual(r["longest_interval_ms"], 150.7)
        self.assertEqual(r["longest_interval_window"], 3)
        self.assertEqual(r["warning_timings"]["dt_ms"]["max"], 99)

    def test_missing_peak_or_short_segment_is_not_silently_extrapolated(self):
        lines = [report(), report().replace("longest 56.3", "truncated")]
        self.assertIsNone(stats.select(lines)["longest_interval_ms"])
        for start, count in [(0, 1), (1, 0), (3, None), (2, 2)]:
            with self.assertRaises(ValueError):
                stats.select(lines, start=start, count=count)
        with self.assertRaises(ValueError):
            stats.select(lines, list_runs=True, count=1)

    def test_compare_rates_rather_than_raw_counts(self):
        a = stats.select([report() + "; hitches 3 at threshold 65000 us"])
        b = stats.select([report(300, 10_000_000) + "; hitches 4 at threshold 65000 us"])
        result = stats.compare(a, b)
        self.assertIsNone(result["hitch_comparison_skipped"])
        delta = result["candidate_minus_baseline"]
        self.assertEqual(delta["present_fps"], 10)
        self.assertEqual(delta["hitches_per_minute"], -12)
        self.assertAlmostEqual(delta["mean_interval_ms"], 1000 / 30 - 50)

    def test_compare_withholds_rates_for_incompatible_thresholds(self):
        a = stats.select([report() + "; hitches 3 at threshold 65000 us"])
        for suffix in ("", "; hitches 0 at threshold 0 us", "; hitches 3 at threshold 40000 us"):
            result = stats.compare(a, stats.select([report() + suffix]))
            self.assertTrue(result["hitch_comparison_skipped"])
            self.assertIsNone(result["candidate_minus_baseline"]["hitches_per_minute"])

    def test_compare_two_clips_from_one_launcher_log(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "log"
            path.write_text("\n".join([report(10), report(), 'vodka build version="2"', report(80)]))
            out = io.StringIO()
            with redirect_stdout(out):
                stats.main([str(path), "--run", "1", "--start-window", "2", "--windows", "1",
                            "--compare", str(path), "--compare-run", "2", "--compare-start-window", "1"])
            self.assertEqual(json.loads(out.getvalue())["candidate_minus_baseline"]["present_fps"], -4)

    def test_issue_table_distinguishes_unavailable_and_zero_rates(self):
        rows = [report(), 'vodka build version="local"', report() + "; hitches 0 at threshold 0 us",
                'vodka build version="local"', report() + "; hitches 0 at threshold 65000 us"]
        text = stats.markdown(stats.select(rows, list_runs=True))
        self.assertIn("| unknown | n/a |", text)
        self.assertIn("| off | n/a |", text)
        self.assertIn("| 65 | 0.00 |", text)
        a, b = stats.select(rows, run=1), stats.select(rows, run=3)
        self.assertIn("unknown threshold", stats.markdown(stats.compare(a, b)))
        self.assertIn("changed by +0.00", stats.markdown(stats.compare(b, b)))

    def test_issue_table_excludes_log_paths_and_untrusted_build_text(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "personal.log"
            path.write_text('vodka build version="dev" build="VODKA-BUILD-ID:private|name;"\n' + report())
            out = io.StringIO()
            with redirect_stdout(out):
                stats.main([str(path), "--markdown"])
            self.assertIn("| 1 | unknown | 1-1 | 5.00 | 20.00 |", out.getvalue())
            self.assertNotIn("private", out.getvalue())
            self.assertNotIn("personal", out.getvalue())
