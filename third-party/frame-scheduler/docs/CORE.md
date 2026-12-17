# Offline timing core

## Build and test

Requires Python 3 and GCC or Clang with C++17 support; no third-party runtime dependencies.

```sh
python3 tools/test_core.py
python3 tools/test_core.py --sanitize  # Linux GCC/Clang
./build/replay_synthetic             # JSON synthetic comparisons
```

On Windows use `py -3 tools/test_core.py` and `build\replay_synthetic.exe`. Run from a developer environment with Clang and its linker configured. Set `CXX` to select the GCC/Clang compiler. CI exercises Linux, macOS and Windows separately; check the run before claiming a platform passed.

## API and units

`include/frame_scheduler/core.hpp` is a header-only, application-neutral C++17 core. All timestamps and delays are milliseconds in one adapter-supplied monotonic clock domain. Keep the origin reasonably near the current session to preserve floating-point precision.

- `TimingConfig`: output frequency and fixed minimum interpolation delay. Absolute deadlines use `start + slot * period`, not repeated rounded increments.
- `Candidate`: ID, content time, GPU-ready time and real/generated flag. A finite ready timestamp means the adapter has verified completion at that time. Pending candidates can be modeled offline; do not substitute an optimistic predicted time for a real GPU fence.
- `select`: stateless nearest eligible image selection. Rejects not-ready candidates at the original cutoff, content no newer than the last selected image, and content beyond the half-refresh future limit. Prefers a real frame on an exact tie. There is deliberately no lower age cutoff: an old completed image can advance the display if it is newer than the last shown image and no closer eligible image exists. Once shown, its timestamp cannot be selected again. Scene/pause freshness is handled by adapter reset/re-anchoring; reserve coverage means selectability under this policy, not a guarantee of low motion error.
- `FrameBuffer`: bounded pending metadata, fixed delay, last content time and strictly advancing submitted deadlines. No GPU textures or fence ownership.
- `coverage`: uses the same selector with readiness frozen at the current time. Counts consecutive covered future slots without changing live state, stops at the first gap, and does not count a duplicate timestamp twice. Its millisecond result is whole-slot coverage, not sub-frame deadline slack.

Example:

```cpp
#include "frame_scheduler/core.hpp"
frame_scheduler::TimingConfig config{60.0, measured_base_delay_ms};
frame_scheduler::FrameBuffer buffer(config, 32);
buffer.set_fixed_delay(config.period_ms()); // or 0 / half a period
buffer.push({frame_id, content_time_ms, verified_ready_ms, is_real});
auto decision = buffer.present(display_deadline_ms, submission_cutoff_ms);
if (decision.selected) {
    // Adapter submits the corresponding retained texture.
} else if (decision.missed) {
    // Adapter holds its last image; record a missed initialized slot.
} // Before the first selected frame, an empty selection is startup waiting.
```

The example uses adapter-provided identifiers and times; it is not a complete presentation loop.

## Ownership and safety contract

- Single-owner/single-thread core. The adapter synchronizes producer publication and consumer access; do not concurrently mutate this object.
- `push` returns false on full capacity, duplicate pending ID, or content already superseded by the selected image. The caller must observe rejection. This first version rejects overflow rather than silently evicting retained resources; the adapter chooses any safe obsolete-work discard policy.
- Retiring metadata does **not** release a texture. The adapter retains resources until all GPU reads and presentation uses are complete. It must also retain the last displayed image through a hold.
- The caller derives deadlines from the absolute clock and skips expired slots after pauses. This core does not wait, call Present, schedule threads or prevent a caller from submitting obsolete deadlines in a burst. `reset()` clears pending metadata, selection history and optional delay for a scene/backend/timeline change; the caller re-anchors the display clock and retires old resources safely.
- Fixed extra delay is bounded to one refresh. Configure it before a replay/live run; changing it abruptly is not the planned gradual adaptive transition. The configuration does not move physical display deadlines.
- Invalid finite-range configuration, nonfinite timestamps, non-advancing presentation deadlines and a cutoff beyond its deadline are rejected with `std::invalid_argument`.

## Deliberately not implemented yet

Adaptive history windows, requested-versus-applied adaptive policy, slew-limited transitions, sub-frame slack, per-slot rejection-reason export, recorded-trace import, GPU adapters, runtime resource retirement and measured input latency remain separate work. These are not implied by the fixed-delay prototype.

## Synthetic experiment

`tools/replay_synthetic.cpp` makes evenly spaced source pairs. Each real frame and its generated intermediates become available at the second source timestamp, plus injected delay on every ninth pair. Base delay equals one source interval plus 1 ms of scheduling slack. Each case excludes two seconds of warmup and measures ten seconds (600 deadlines) at 60 Hz. The three fixed modes share identical arrivals and physical deadlines.

The JSON reports missed slots, longest repeat streak, p95 motion-step error including holds, median displayed-content age, rejected stale arrivals, capacity rejections and monotonicity. Reported rejection counts cover warmup as well as measurement. Frame age is **not measured PC/input latency**; that field is explicitly null.

The suite covers six fixed source-rate/multiplier combinations and recurring 0/5/10/20/40/100 ms readiness delays in each fixed mode. It is not yet the full variable-rate, isolated-spike, adaptive or live acceptance matrix.
