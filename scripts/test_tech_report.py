"""Small fixtures for the optional Tracy/log summary. Run with unittest."""
from pathlib import Path
import runpy
import unittest

report = runpy.run_path(str(Path(__file__).with_name("tech-report.py")))


class ReportTest(unittest.TestCase):
    def test_resource_bytes_and_workers_are_separate_from_frame_percentiles(self):
        lines = [
            "2026-01-01T00:00:00Z INFO starting",
            "2026-01-01T00:00:01Z INFO redundant work skipped table_words=20 empty_commands=2",
            "2026-01-01T00:00:01Z INFO BC texture mappings bc=7 expanded=0",
            "2026-01-01T00:00:02Z INFO list translation worker=0 jobs=7 busy_us=15",
            "2026-01-01T00:00:03Z INFO list translation worker=0 jobs=2 busy_us=7",
            "2026-01-01T00:00:03Z INFO list translation worker=1 jobs=1 busy_us=2",
            "2026-01-01T00:00:04Z INFO texture inventory pool=Textures single=0 writable=1048576 chain=0 bc=0 coarse_views=0",
            "2026-01-01T00:00:05Z INFO stall on draw/dispatch ms=82",
        ]
        metrics = report['analyze'](lines, 1, 4)
        self.assertIsNone(metrics['fps'])
        self.assertEqual(metrics['totals']['bc'], 7)
        self.assertEqual(metrics['totals']['expanded'], 0)
        self.assertEqual(metrics['totals']['table_words'], 20)
        self.assertEqual(metrics['translator_windows']['0'], {'jobs': 9, 'busy_us': 22})
        self.assertEqual(metrics['inventory_mb']['Textures']['writable'], 1)
        self.assertEqual(metrics['stalls_ms']['count'], 0)

    def test_queue_and_writer_costs_use_their_own_frame_windows(self):
        lines = [
            "2026-01-01T00:00:00Z INFO the title's frame in the layer (LARP_CARD_TIMES), per frame over 100 frames: calls: ExecuteCommandLists 2.00 (1.0, 3.0)",
            "2026-01-01T00:00:01Z INFO the title's frame in the layer (LARP_CARD_TIMES), per frame over 300 frames: calls: ExecuteCommandLists 4.00 (2.0, 7.0)",
            "2026-01-01T00:00:02Z INFO heapfeed writer waits frame=200 interval_frames=100 count=1 total_us=123 max_us=123",
            "2026-01-01T00:00:03Z INFO heapfeed writer waits frame=300 interval_frames=100 count=0 total_us=0 max_us=0",
        ]
        result = report['analyze'](lines, 0, 3)
        self.assertEqual(result['execute'], {'frames': 400, 'ms_per_frame': 3.5})
        self.assertEqual(result['writer_waits']['frames'], 200)
        self.assertEqual(result['writer_waits']['us_per_frame'], .615)
        legacy = [lines[2].replace(' interval_frames=100', '')]
        self.assertIsNone(report['analyze'](legacy, 0, 3)['writer_waits']['us_per_frame'])
        self.assertEqual(report['analyze'](legacy, 0, 3, 300)['writer_waits']['us_per_frame'], .41)

    def test_legacy_and_empty_intervals(self):
        self.assertEqual(report['stats']([])['p99'], None)
        self.assertEqual(report['stats']([10, 30, 20])['p95'], 29)
        self.assertEqual(report['analyze']([], 0, 1)['totals'], {})
        self.assertEqual(report['cpu_summary']([], 0, 1)['core_mean_pct'], [])


if __name__ == '__main__':
    unittest.main()
