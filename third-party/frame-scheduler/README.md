# Frame Scheduler integration groundwork

This feature branch imports the reviewed application-neutral C++17 timing core as an isolated component. **It is not wired into VODKA's Rust renderer, frame-generation backend or swap chain.** Stock rendering, presentation, settings and shader-cache behavior are unchanged.

The universal implementation remains independent of VODKA. This copy is a starting point for a capability-checked VODKA adapter, not a claim of cross-application compatibility or game-performance improvement.

## Provenance

- Source project: `arshazam1387/frame-scheduler` (owner-access repository).
- Source branch: `feat/offline-frame-buffer`.
- Imported revision: `bf14b0c` (resolve the full revision from that repository when updating).
- VODKA base revision: `6a4f304a73eb96a7ba3504a956ec93f4d6527614`.
- The core, C++ tests, Python replay integration test, synthetic replay tool and API guide are copied unchanged. Only `tools/test_core.py` is adapted: its call to the standalone project's planning-workspace validator is omitted because those agent plans are intentionally not vendored.
- No game files, captures, private reports, local agent instructions or proprietary SDK binaries are included. Existing VODKA license and third-party attribution remain intact.

## Test the imported component

From the repository root, with Python 3 and GCC/Clang:

```sh
python3 third-party/frame-scheduler/tools/test_core.py
python3 third-party/frame-scheduler/tools/test_core.py --sanitize
```

The sanitizer command is for supported Linux GCC/Clang environments. On Windows use `py -3` from a configured Clang/MSVC developer environment. This component has a separate build directory and does not build or run VODKA. See [API and experiment details](docs/CORE.md).

## Integration capability gate

See [VODKA presentation ownership and capability evidence](docs/VODKA-INTEGRATION.md). Static tracing establishes that the current DLSS route delegates generated-image presentation to Streamline and exposes no individual generated-output texture to the portable selector. Keep the stock pacer in control; do not add a second pacer at the host Present call. This does not certify a stock build or hardware behavior.

A documented route around this wrapper limitation is the [direct NGX DLSS-FG backend](docs/DIRECT-NGX-DLSSG.md): caller-owned output textures and application-owned presentation, including explicit MFG count/index controls. It is an implementation candidate, not a working adapter yet.

## Integration gates — not completed

1. Trace the Rust renderer's frame-generator backend and final presentation owner. Establish whether individual real/generated images can be retained and selected safely.
2. Decide the Rust-to-C++ boundary (or an independently tested native Rust implementation) before adding a dependency. No FFI, unsafe Rust or new Cargo dependency is introduced by this import.
3. Keep textures, GPU fences and resource retirement in the VODKA adapter. The core owns timing metadata only. Do not compete with a backend-controlled pacer.
4. Add baseline capture, rollback and off-by-default integration controls before any live selection change. Preserve resolution, DLSS, Reflex and other test settings.
5. Validate GPU resource lifetime, resize/reset, render/presentation locks and actual displayed intervals on hardware. Report input latency separately from simulated frame age.

Adaptive buffering, gradual delay transitions and the live adapter are not implemented. There is no runnable VODKA performance-test build from this branch yet.
