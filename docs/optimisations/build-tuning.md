# Build-level tuning: PGO and what to try after it

## PGO (implemented, see `linux/build-pgo.sh`)

`apps/larp` has a `pgo-dump` feature: with `-Cprofile-generate`, a thread resets the counters at
`LARP_PGO_RESET_AT_SECS` (default 240, after menus and shader compilation) and writes the profile
once at `LARP_PGO_DUMP_AT_SECS` (default 690). The thread exists because test harnesses usually end
a run by killing the game, and the LLVM runtime writes only on a clean exit.

```sh
export PATH=$HOME/.local/bin:$HOME/.cargo/bin:$PATH
bash linux/build-pgo.sh gen     # target-pgo-gen/.../vodka.exe, instrumented
# play 2-3 runs with LLVM_PROFILE_FILE=<writable dir>\vodka-pgo-%p.profraw, copy them to pgo/raw/
bash linux/build-pgo.sh merge   # PGO_PROFRAW=<glob> to point at the raw files
bash linux/build-pgo.sh use     # target-pgo-use/.../vodka.exe
```

Notes from doing it on the measured rig (Wine, Ryzen 5 7600X):

- `llvm-profdata` must be rustc's (`rustup component add llvm-tools`); the script finds it.
- In this LLVM, mismatch warnings are on by default (`-pgo-warn-mismatch` no longer exists).
- Only Rust code is instrumented; the C/C++ parts (libdeflate, mimalloc, D3D12MA) are not.
- The instrumented exe runs at about 46 fps median against about 52 for release in the same scene.
- The PGO exe is about 1.3 MB smaller than plain release (29.2 vs 30.5 MB), because cold code is
  optimised for size.
- A profile only fits the commit it came from. Any source change: redo gen, collection, merge, use.

Results: release vs PGO in `../linux-cpu-tuning.md`. In short, 2.8% lower frame time at 8k draws,
10th-percentile fps 40.3 → 44.5, and submit-thread `preparing` 6.0 → 5.6 ms.

## Next experiments (one variable at a time, A/B interleaved)

1. **PGO + `codegen-units = 1`** (`VODKA_PROFILE=local`). With fat LTO already on, the gain from one
   codegen unit is usually small, but PGO's inlining decisions get to see the whole crate.
2. **PGO + `-C target-cpu=znver4`**. The binary is then for Zen 4 only. Keep it a local build.
3. **Instrument C/C++ too**: `CFLAGS=-fprofile-instr-generate` for the `cc` builds. Not worth it
   unless a perf profile shows mimalloc or libdeflate above a few percent.
4. **Context-sensitive PGO** (`-Cllvm-args=-cspgo...`, a second instrumented pass on top of the PGO
   build): another 1–3% on some codebases, at double the collection cost. Only after 1 and 2.
5. **BOLT** does not apply: it handles ELF, not PE/COFF.
