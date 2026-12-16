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
