# Optional FastFlow and OpenMP scheduling

The default build uses Rust and does not need FastFlow headers. To build both
native backends, use Windows x64 with the MSVC C++ tools and OpenMP support.
Run the following from the repository root.

```powershell
git submodule update --init fastflow
cargo build --locked --release --target x86_64-pc-windows-msvc -p larp --bin vodka --features spm
```

The feature build links the MSVC OpenMP runtime and requests an 8 MiB executable
stack reserve. Set one of the following in the shell that starts VODKA.
The runtime reads the selection once per process.

| PowerShell setting | Behavior |
|---|---|
| `$env:VODKA_SPM = "fastflow"` | Reuse the FastFlow parallel-for pool |
| `$env:VODKA_SPM = "openmp"` | Use static OpenMP scheduling |
| `Remove-Item Env:VODKA_SPM -ErrorAction SilentlyContinue` | Use the existing Rust scheduling policy |

Set `$env:VODKA_SPM_TRACE = "1"` to print batch sizes and elapsed times
to stderr. Unset the variable to disable tracing. Timings include the join
and are not frame times.

## Work distribution

The scheduler subtracts two from the available logical processor count and
clamps the result to 1 through 8. This budget covers participating jobs.
It does not set CPU affinity or cap the process thread count.

- VODKA sizes the pipeline compilation, thin command translation and
  DirectStorage pools independently of this budget. Each pool follows its
  existing allocation policy and worker overrides. Optional helpers can
  run alongside these pools, so total CPU use can exceed the helper budget.
- GPU memory refresh helpers and texture detiling borrow available slots.
  Detiling keeps the existing size thresholds and disjoint output bands.
  A busy native backend falls back to the caller. GPU submission order is
  unchanged. Submission threads can reuse bounded temporary vectors.
- Offline shader translation and preparation use at most two workers.
  Preparation keeps its producer and consumer threads. Shader indexing uses
  the native backend to hash independent chunks before ordered insertion.
- Pipeline translation and DXIL reload coordinate requests for the same
  shader container and variant. Each caller checks the cache normally after
  acquiring its turn. Computing the coordination key costs an additional
  hash per request. The shader translator, cache source, on-disk format and
  fingerprint algorithm are unchanged. Existing entries remain eligible
  under the same hardware and settings.
