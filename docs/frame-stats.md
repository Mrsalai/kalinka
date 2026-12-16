# Compare frame times from logs

Run `scripts/frame_stats.py` from the repository root with Python 3.10 or later. It reads a runtime log or the launcher's combined log using only the standard library. The default output is JSON. Add `--markdown` for a table you can paste into an issue. The table includes build IDs and aggregate measurements and omits paths and raw log lines.

## Choose a run

```sh
python scripts/frame_stats.py launcher.log --list --markdown
python scripts/frame_stats.py launcher.log --run 2
```

A launch marker starts a new session even if the build stays the same. Only sessions with complete `total interval` reports receive a number, starting at 1. A fragment before the first marker can appear as an unknown build. Use separate files if the log lacks launch markers. A log with multiple runs requires an explicit selection.

## Compare the same stretch of a drive

Use the same save, route, graphics settings, frame generation mode, cache state and hitch threshold. Change one setting at a time. Repeat in both orders to check for warmup effects. Note the GPU, driver, CPU, RAM and the setting you changed alongside the table.

```sh
python scripts/frame_stats.py before.log --compare after.log --start-window 4 --windows 12 --markdown
python scripts/frame_stats.py launcher.log --run 1 --compare launcher.log --compare-run 2 --start-window 4 --compare-start-window 6 --windows 12
```

Window numbers start at 1 within each run. Each report usually covers about five seconds. Use the original log to choose corresponding sections. The examples select 12 complete reports per run, skipping three reports at the start of the baseline. A short run fails the requested count. Menus, loading and pauses can all affect the result.

## Interpret the results

- Present FPS uses the sum of reported frame counts divided by their total duration. It measures the title's presents. Generated display frames are outside that measurement. The shorter overlapping FPS lines are ignored.
- The longest interval is the largest reported value across the selected windows. The JSON gives its original window number. Window percentiles cannot reconstruct a whole-run p99.
- The runtime reports hitches at or above `LARP_HITCH_MS` (65 ms by default). Startup compilation suppresses hitch warnings. The rate uses the whole selected duration, so choose gameplay windows. A zero threshold disables tracking. Disabled and older logs without exact counts have a null rate. A rate difference requires matching positive thresholds.
- Logged warnings may be filtered. The JSON summarizes their individual counters in milliseconds, including `thin_wait_ms`. Samples can overlap across threads. Never add their durations together. A warning belongs to the next complete report, so the unfinished tail is excluded. Use intact logs, as missing lines can affect this association.
- Differences are candidate minus baseline. A single comparison cannot establish why a change occurred.

Run the synthetic tests with `python -B -m unittest discover -s scripts/tests -p test_frame_stats.py`.
