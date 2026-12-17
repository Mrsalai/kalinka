"""Offline checks for the Linux GPU smoke test."""
import unittest

from check_gpu_log import check

FRAME = "larp_gpu::host: 40.8 fps, 24.5 ms/frame (5.2 ms preparing)"
AGE = "larp_gpu::texevents: view age (on): 50376 views made ahead; title slots"
FG = "larp_gpu::dlssfg: DLSS frame generation: running status=0x0 presented_each=2"


class GpuLogTests(unittest.TestCase):
    def test_stock_build(self):
        self.assertIsNone(check([FRAME]))

    def test_no_frames(self):
        self.assertIn("frame", check([AGE, FG]))

    def test_missing_or_inactive_guard(self):
        for sample in ["", AGE.replace("on)", "off)"), AGE.replace("50376", "0")]:
            with self.subTest(sample=sample):
                self.assertIn("view age", check([FRAME, sample], view_age=True))

    def test_fg_config_is_not_presentation(self):
        for sample in ["DLSS frame generation: on", FG.replace("=2", "=1"), FG.replace("0x0", "0x1")]:
            with self.subTest(sample=sample):
                self.assertIn("DLSS", check([FRAME, sample], fg=True))

    def test_presentation_after_warmup(self):
        lines = [FRAME, AGE, "setDynamicMFGParams failed with status 1",
                 FG.replace("=2", "=1"), FG]
        self.assertIsNone(check(iter(lines), view_age=True, fg=True))

    def test_late_failure_wins(self):
        for error in ["host GPU device removed after 15 submissions", "VK_ERROR_DEVICE_LOST",
                      "card wait for the relay exceeded LARP_CARD_WAIT_BOUND_S after 30 s"]:
            with self.subTest(error=error):
                self.assertIn("GPU", check([FRAME, AGE, FG, error], view_age=True, fg=True))


if __name__ == "__main__":
    unittest.main()
