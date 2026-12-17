"""Check a single Linux play log without starting the game or printing user data."""
import argparse
from pathlib import Path
import re
import sys


def check(lines, *, view_age=False, fg=False):
    frames = views = presented = False
    for number, line in enumerate(lines, 1):
        if ("host GPU device removed" in line or "VK_ERROR_DEVICE_LOST" in line
                or "exceeded LARP_CARD_WAIT_BOUND_S" in line):
            return f"GPU failure at line {number}"
        if " fps, " in line and " ms/frame" in line:
            frames = True
        if "view age (on):" in line and re.search(r"view age \(on\): [1-9]\d* views made ahead", line):
            views = True
        if "DLSS frame generation: running" in line and re.search(
            r"\bstatus=0x0\b.*\bpresented_each=[2-9]\b", line
        ):
            presented = True

    if not frames:
        return "No frame timing sample"
    if view_age and not views:
        return "No active view age sample with views made ahead"
    if fg and not presented:
        return "No successful DLSS multi-frame presentation sample"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--view-age", action="store_true", help="require the Wine texture view guard")
    parser.add_argument("--fg", action="store_true", help="require a successful DLSS-G presentation")
    args = parser.parse_args()
    try:
        with args.log.open(encoding="utf-8", errors="replace") as lines:
            error = check(lines, view_age=args.view_age, fg=args.fg)
    except OSError as exc:
        parser.error(exc.strerror)
    if error:
        print(error, file=sys.stderr)
        return 1
    print("GPU smoke checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
