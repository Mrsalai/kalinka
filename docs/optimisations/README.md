# Optimisation proposals (CPU-bound Wine rigs)

Findings from reviewing the code after the Wine tuning and PGO work on `cpu-wine-tuning`.
Measured state and methods are in [`../linux-cpu-tuning.md`](../linux-cpu-tuning.md). Every item
here is a proposal. Measure before and after with `linux/fps-summary.py --min-draws 3000` over
interleaved runs.

Suggested order, highest expected gain per effort first:

| # | Proposal | Kind | Effort | Expected |
|---|---|---|---|---|
| 1 | [Coalesce per-draw refresh steps](refresh-coalescing.md) | CPU, submit thread | medium | several ms/frame of `preparing` at 6k+ draws |
| 2 | [gameinput sleeps through `short_sleep`](wine-sleeps-and-threads.md) | wineserver | trivial | ~1k fewer server requests/s |
| 3 | [Small per-draw costs](per-draw-small-costs.md) (Arc clones, rt hooks, scratch Vecs) | CPU, translators | small | small each, less cache-line traffic |
| 4 | [Range invalidation instead of an epoch per title copy](copy-epoch-ranges.md) | CPU + driver | medium | medium to high if copies interleave with draws |
| 5 | [GPU and driver call churn](gpu-and-driver.md) (vertex buffers, descriptor re-creation, vkd3d options) | driver CPU | small to medium | depends on 4 |
| 6 | [Build tuning after PGO](build-tuning.md) (codegen-units, znver4, CSPGO) | build | small | 0–3% each |

Remember that any code change needs a fresh PGO profile when PGO builds are in use.
