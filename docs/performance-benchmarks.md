# Performance benchmarks and PGO builds

Two tools live in `scripts/`. `bench-regression.ps1` (with `bench_parse.py`) compares logs of baseline and candidate sessions and fails when frame rate or hitches get worse. `build-pgo.ps1` builds a profile-guided `vodka.exe` and retrains its profile. Neither script starts the game: you record the sessions yourself.

A faster frame can come from a lost draw. Pair every timing comparison with a [visual regression check](visual-regression.md).

## What the parser reads

`bench_parse.py` uses only the Python 3.10+ standard library. It reads the runtime's tracing output. That is either the stderr of `vodka.exe run ... --execute` or the launcher's `logs\launcher.log` (Console → Open Logs Folder), whose `[stderr]` prefixes and colour codes it ignores.

| Log line (source) | Used for |
| --- | --- |
| `times between presents over N frames: shortest ... median ... 95th percentile ... 99th ... longest ...` (`larp-gpu/src/host.rs`, every 5 s) | Frame-time percentiles, 1% and 0.1% lows, mean FPS, measured time |
| `N fps, N ms/frame (N ms preparing: copies ...; N ms on the GPU; N ms copying back ...), N draws/frame` (`host.rs`, every 5 s) | Median FPS, CPU preparation, GPU wait, draws and copies per frame |
| `hitch: frame interval exceeded threshold dt_ms=... copies_ms=... copyback_ms=...` (`host.rs`) | Hitch counts and the copies during hitches |
| `DLSS frame generation: paused for frame reason=...` (`dlssfg.rs`) | Frame generation pauses by reason (`plain`, `no_inputs`, `no_camera`) |
| `pipeline: stall on draw/dispatch ms=... kind=...` (`pipeline/make.rs`, 50 ms or more) | PSO stall count, longest and total |
| `pipeline: a draw or dispatch is still waiting for it`, `host submission: slow, over 250 ms` | Waits over 60 s, slow submissions |
| `card memory summary ... card_mb=... budget_mb=...` (`cardmem.rs`, about every 900 frames) | Peak VRAM and its share of the budget |
| `the card's time by what ran (LARP_CARD_TIMES), ...` (`cardzones.rs`) | GPU time by kind of work and by last-stage program, top 20 |

Some figures are approximate:

- Frame-time percentiles are rebuilt from each 5-second window's five quantiles, then pooled. The 1% low is `1000 / ` the frame-weighted mean of the windows' 99th percentiles. The runtime measures those exactly. The 0.1% low comes from the pooled rebuild, whose tail between a window's 99th percentile and its longest interval is interpolated.
- Hitch lines are written only for frames at or above `LARP_HITCH_MS` (65 ms by default). Buckets at or above that threshold are exact counts. The report marks lower buckets (`>33ms`, `>50ms`) as estimates from the rebuilt distribution. For exact counts there, record with `LARP_HITCH_MS=30`. The parser reads the lower threshold from the hitch lines.
- A shader missing from one report's top 40 was below that cut, not idle. Its average comes from the reports that list it.
- Hitches during startup are not logged (`pipeline::startup_active`).

## Record comparable sessions

1. Build both executables the same way (`scripts\build-release.ps1`, or `build-pgo.ps1` for a PGO build). Copy each into its own copy of the install, each with its own warm shader and pipeline cache. A cold cache measures compilation, not play.
2. Pick one route and keep it fixed: the same save, settings, resolution, upscaler, frame generation, frame cap, VSync and console profile. Useful routes are the prologue's opening sequence, a walk through the densest city district (7000+ draws per frame on the frame lines) and fast driving across districts. Fast driving stresses streaming, copies and pipeline creation, which is where hitches come from.
3. Leave `LARP_CARD_TIMES` unset for frame-time sessions. It costs about 30% of the frame rate. Record GPU-time A/Bs as separate sessions with `LARP_CARD_TIMES=1`, and compare them only with each other.
4. Record two or more sessions per side, alternating builds (A, B, A, B) in the same stretch of hours. One hitch can decide a single session's 1% low. Results also drift over hours of back-to-back sessions.
5. Keep one session per log file. `launcher.log` is appended to, so move it aside after each session. Put each side's logs in a folder of their own, such as `logs\main\` and `logs\branch\`.

## Compare

```powershell
.\scripts\bench-regression.ps1 -Baseline logs\main -Candidate logs\branch -SkipSeconds 60 `
    -BaselineLabel main -CandidateLabel branch
```

`-SkipSeconds` drops presented time at the start of every session, such as loading and the first streaming. `-StartAfter '<regex>'` starts at a log line instead. The script writes `report.json` and a self-contained `report.html` (dark theme, inline SVG, no network) into `target\bench-reports\<time>` or `-OutDir`. It prints a summary. `-DryRun` checks the inputs and prints the command without running it.

The gates, and their switches:

| Gate | Default | Switch |
| --- | --- | --- |
| Median FPS drop | over 2% fails | `-MaxFpsDropPct` |
| 1% low FPS drop | over 5% fails | `-MaxLowDropPct` |
| More >65 ms hitches, scaled to the baseline's measured time | more than 0 fails | `-MaxHitchIncrease` |
| p99 frame time rise (window mean) | off | `-MaxP99IncreasePct` |

Exit codes: `0` no gate failed, `1` a gate failed, any other value an error. `-ReportOnly` exits `0` even when a gate fails. Running `bench_parse.py` directly takes the same options (`--baseline`, `--candidate`, `--json`, `--html`, `--fail-on-regression`, `--max-*`). Given only log paths, it summarises one run. A gate whose data is missing on one side shows `no data` and does not fail.

Before trusting a delta, read the session table at the end of the report. The sessions of one side should agree with each other more closely than the two sides differ.

## PGO build

`build-pgo.ps1` uses the release settings of `build-release.ps1`: `-Ctarget-cpu=x86-64-v3`, `lto = "fat"`, one codegen unit, `--locked` and `--target x86_64-pc-windows-msvc`. With `--target`, the PGO flags stay out of build scripts. Flags go through `CARGO_ENCODED_RUSTFLAGS`, so a profile path with spaces stays one argument. Each build gets a fresh `VODKA-BUILD-ID` (commit and UTC time). After the build the script checks that the executable carries exactly that ID. It also checks that the executable imports `_Mtx_init_in_situ`, which D3D12MA's `_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR` gives it, and that the LLVM profile runtime is present (instrumented build) or absent (PGO build).

Requirements: the toolchain's `llvm-profdata` (`rustup component add llvm-tools` in the checkout, so that `rust-toolchain.toml` picks the right toolchain), DXC as for any build, and a committed checkout for the final build (`-AllowDirty` for test builds). If `llvm-profdata` is not in the Rust sysroot, the script also looks for `LLVM_PROFDATA`, `LLVM_PATH`, `%ProgramFiles%\LLVM` and `PATH`, and warns when that copy's LLVM version differs from rustc's. A different version may refuse the `.profraw` format.

Any stage runs with `-DryRun`: it prints the environment and commands and checks what it can without compiling, merging or writing files.

### 1. Instrument

```powershell
.\scripts\build-pgo.ps1 -Stage Instrument
```

This builds `target\pgo-instrument\x86_64-pc-windows-msvc\release\vodka.exe` with `--features pgo-instrument` and prints recording instructions. If `.profraw` files of an earlier build are in the profile folder (`target\pgo\profiles`), it stops. `-Force` moves them into a `stale-<time>` subfolder.

Record the training sessions with that executable in a copy of the install:

```powershell
$env:LLVM_PROFILE_FILE = 'C:\path\to\vodka\target\pgo\profiles\vodka-%p-%m.profraw'
# then start vodka-launcher.exe or vodka.exe run ... --execute from this window
```

Train on what players do, one 5-10 minute session each: the prologue, the dense city, and fast driving. Quit from the title's menu. The profile runtime writes its file when the process exits, so a crash, a kill or a device removal leaves nothing. Frame rates of the instrumented build are not results.

> **Profile flush at exit.** The title ends its process with `TerminateProcess` (`end()` in `crates/larp-hle/src/modules/lifecycle.rs`, and the title's own `TerminateProcess` of itself in `modules/kernel.rs`). That call skips the C runtime's exit handlers, including LLVM's profile write. The `pgo-instrument` feature, which only `-Stage Instrument` passes, calls `__llvm_profile_write_file` just before it (`flush_profile`), so a clean quit writes its `.profraw`. Other builds don't have the feature and so don't link against the profile runtime. Building with the feature but without `-Cprofile-generate` fails at link time. A crash, a kill or a device removal still writes nothing, and Merge stops with an error when no profile was written.

### 2. Merge

```powershell
.\scripts\build-pgo.ps1 -Stage Merge
```

Merge skips empty `.profraw` files with a warning. It runs `llvm-profdata merge` and then reads the result back with `llvm-profdata show --detailed-summary`. It refuses a profile with no functions. It writes `target\pgo\vodka-merged.profdata` and `vodka-merged.profdata.json`, which holds the hash, commit, inputs and summary. It prints the function and counter totals. It refuses to replace an existing profile without `-Force`. It warns when the profiles come from an earlier commit than the checkout's.

### 3. Build

```powershell
.\scripts\build-pgo.ps1 -Stage Build
```

This builds `target\pgo-use\x86_64-pc-windows-msvc\release\vodka.exe` with `-Cprofile-use`. It stops when the profile changed after Merge recorded it. It warns when the profile was merged at another commit.

Then measure the result. Record sessions of the plain release build and the PGO build on the same route and compare them with `bench-regression.ps1`. Ship the PGO build only if it passes the gates and the visual check.

### Package a PGO build

`build-release.ps1 -SkipBuild` packages the executables in one target folder only when `vodka.exe` and the launcher carry the same build ID. Build the launcher's web UI (`pnpm install --frozen-lockfile`, `pnpm run build` in `launcher\`). Then build `launcher\src-tauri` with `cargo build --release --locked`, with `VODKA_BUILD_ID` set to the PGO build's ID (printed by `-Stage Build`) and `CARGO_TARGET_DIR` set to `target\pgo-use\launcher`. Then run `.\scripts\build-release.ps1 -TargetDir target\pgo-use -SkipBuild`.

### When to retrain

The profile matches functions by their control flow. A function that changed since the profile was recorded gets built without one, so the gain fades as the code moves. Retrain (Instrument, record, Merge, Build) after these changes:

- changes to the per-frame hot paths (`larp-gpu` submission, draw and copy code, `larp-hle` modules the title calls each frame);
- a Rust toolchain update. A new LLVM version can make `llvm-profdata` or `-Cprofile-use` reject the old profile;
- before a release that ships a PGO build, so that the profile is at the release commit.

After retraining, compare the new PGO build with the old one using `bench-regression.ps1`. A profile can also make a build slower: one trained mostly on menus, or on one district only, optimises the wrong code.

## Tests

```powershell
python -B -m unittest discover -s scripts\tests -p "test_bench_parse.py" -v
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\tests\test-build-pgo.ps1
```

The Python tests feed `bench_parse.py` synthetic logs in the runtime's format. The PowerShell test parses both scripts with Windows PowerShell's parser and runs every `build-pgo.ps1` stage with `-DryRun`. It runs Merge against a stand-in `llvm-profdata`, and it runs `bench-regression.ps1` with passing and failing inputs. None of them builds or starts the game.
