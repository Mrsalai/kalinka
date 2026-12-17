"""End-to-end checks of synthetic replay; not evidence of real GPU performance."""
import json
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]


class SyntheticReplayTests(unittest.TestCase):
    def test_fixed_delay_rescues_repeated_short_late_arrivals(self):
        binary = ROOT / 'build' / 'replay_synthetic'
        if not binary.exists():
            binary = binary.with_suffix('.exe')
        self.assertTrue(binary.is_file(), 'synthetic replay executable must exist')
        rows = json.loads(subprocess.check_output([str(binary)], text=True))
        cases = {(r['real_fps'], r['multiplier'], r['jitter_ms'], r['extra_frames']): r for r in rows}
        stable = cases[20, 3, 0, 0]
        jitter = cases[20, 3, 5, 0]
        buffered = cases[20, 3, 5, 1]
        self.assertEqual(stable['misses'], 0)
        self.assertGreater(jitter['misses'], 0)
        self.assertLess(buffered['misses'], jitter['misses'])
        self.assertGreater(buffered['median_frame_age_ms'], jitter['median_frame_age_ms'])
        self.assertGreaterEqual(cases[23, 2, 0, 0]['misses'], 140)
        for row in rows:
            self.assertEqual(row['source'], 'synthetic')
            self.assertTrue(row['monotonic'])
            self.assertEqual(row['overflow_rejections'], 0)
            self.assertEqual(row['measured_pc_latency_ms'], None)
            self.assertEqual(row['display_slots'], 600)


if __name__ == '__main__':
    unittest.main()
