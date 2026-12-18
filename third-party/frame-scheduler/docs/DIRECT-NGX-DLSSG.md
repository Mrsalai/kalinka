# Direct NGX DLSS frame generation: output-ownership route

## Decision

Use NVIDIA's documented direct NGX DLSS-FG API as the candidate backend for custom selection. Do not try to obtain output textures through VODKA's existing Streamline wrapper, add a second pacer around its proxy, or substitute FSR generation. API discovery is resolved; implementation, compilation and GPU validation are not complete.

This is real NVIDIA DLSS frame generation with application-owned output textures. It is not DLSS Super Resolution, vendor Dynamic MFG, a DLL patch or reverse-engineered parameter guessing.

## Pinned primary evidence

NVIDIA/DLSS revision `9981c6350dc58c0ce21f024fd65e31e851c31689`:

- [DLSS-FG Programming Guide](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/doc/DLSS-FG%20Programming%20Guide.pdf), document version 310.7.0.
- [D3D12 helpers](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/include/nvsdk_ngx_helpers_dlssg_d3d.h).
- [DLSS-G definitions](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/include/nvsdk_ngx_defs_dlssg.h).
- [SDK license](https://github.com/NVIDIA/DLSS/blob/9981c6350dc58c0ce21f024fd65e31e851c31689/LICENSE.txt).

Guide PDF SHA-256: `acc65d72d88bc2f226bfef1030ea5a82adc0f318fd1143202fa9e74a7a2d95aa`.
D3D12 helper SHA-256: `6335ebcb95de39a361e87fe0257d6ce0723e5d8deaa15db3b35afacf2b3f4220`.

### What makes this usable for our scheduler

- `NVSDK_NGX_D3D12_DLSSG_Eval_Params` has caller-supplied `pOutputInterpFrame` and optional `pOutputRealFrame` (`nvsdk_ngx_helpers_dlssg_d3d.h`:32–44).
- `NGX_D3D12_CREATE_DLSSG` creates `NVSDK_NGX_Feature_FrameGeneration` (46–64).
- `NGX_D3D12_EVALUATE_DLSSG` sets the output-resource parameters and calls `NVSDK_NGX_D3D12_EvaluateFeature_C` on the caller's command list (66–195). The application must execute that list; a returned CPU call does not establish GPU completion.
- Guide section 6, printed pages 17–22: inputs are D3D12 non-pixel-shader-readable; output resources are UAV-writable; interpolated output must match input color size/format. Motion vectors are specified in pixel units after `mvecScale`, unlike VODKA's normalized Streamline constants. Translate the contract, not just the structure names.
- Section 7, printed pages 23–24, explicitly states that the DLSS-FG feature does not handle timing or presentation: the application is responsible. It describes retaining the real image and asynchronously presenting generated images followed by the real frame.
- MFG is supported by `multiFrameCount` and 1-based `multiFrameIndex`: evaluate once for each requested intermediate, changing output target/index each time. Query `NVSDK_NGX_DLSSG_Parameter_MultiFrameCountMax` first; do not infer support from the GPU name. Three generated frames correspond to 4x total output, not three separate source pairs.

## Proposed integration contract

```text
VODKA source scene + depth/motion/camera
  -> direct NGX evaluate into a bounded adapter-owned texture pool
  -> execute D3D12 work and signal output-ready fence
  -> publish candidate metadata + retained texture lease
  -> universal timing selector
  -> sole custom presentation worker / non-Streamline output swap chain
  -> read-completion-fenced retirement and pool reuse
```

For pair A/B with N intermediates, intended intermediate content times are A + j*(B-A)/(N+1), j=1..N, followed by B. These are estimated content times from source timestamps, not vendor-measured timestamps. Log that provenance and confirm output ordering/reset semantics on hardware. The existing offline pair representation must be reconciled before the live adapter reuses it.

Start with an off-by-default, launch-selected direct-backend probe at fixed 2x, then 3x only after a successful runtime capability query. Launch selection avoids pretending the existing Streamline-proxy swap chain can become a plain swap chain by flipping a Boolean. Preserve stock Streamline mode and a clean restart rollback.

## Concrete VODKA seams and required work

1. **NGX lifecycle:** inspect and reuse/safely coordinate the existing NGX machinery in `crates/larp-gpu/src/dlss.rs`; do not independently initialize/shutdown the same device from a second owner. The guide says NGX calls are not thread-safe: serialize all feature calls with existing SR/NR users without holding that lock through presentation waits.
2. **Backend and proxy selection:** select the custom direct path before `Host::presenter` upgrades its DXGI factory. Suppress Streamline DLSS-G generation/pacing on this path. Reflex routing must be explicit; leaving the old module's `active()` assumptions unchanged is not a verified solution.
3. **Frame assembly:** reuse `dlssfg.rs::dispatched` / `submitted` input association, but feed the direct API's own state, unit and camera contracts. Preserve reset propagation and source ordering. Build complete color/HUD inputs with documented semantics; a HUD-less scene alone must not silently replace the expected composed input.
4. **Generation probe:** allocate one retained real and one generated output, record direct evaluation, submit and observe a real fence. First show/save those real GPU outputs in a diagnostic run to prove the backend before enabling selection. Do not fabricate a generated image or label a metadata replay as this gate.
5. **Bounded resource adapter:** add leases and ready/read-retirement fences across at least the planned source intervals; do not reuse the current single-pair picture cache as if reference counting prevented GPU overwrites. Bound pressure and failure behavior explicitly.
6. **Single presentation owner:** move selection/waits outside `Host::present`'s current presenter mutex and outside render-critical/NGX locks. The worker owns final presentation in custom mode; don't run the FSR worker or Streamline pacer alongside it.
7. **Portable core boundary:** decide/test a small Rust/C++ bridge or a verified Rust implementation before calling the vendored C++ selector. No FFI is currently wired.
8. **Lifecycle:** retire all queued GPU reads on resize/reset, scene transition and shutdown; re-anchor timestamps and reset the selector. No runtime backend flip until safe teardown/recreation is implemented and tested.

## Validation and licensing limits

The official API/guide proves a documented route exists; it does not prove the installed DLL/driver accepts it or that custom pacing improves the game. No direct evaluation, Windows compilation, output capture, actual display cadence or input latency has been measured here. Preserve display mode, resolution, DLSS SR and comparable settings; measure actual displayed intervals separately from submitted calls.

Downloaded SDK material stays outside the repository; no NVIDIA headers/binaries are vendored by this research. The NVIDIA SDK has its own license, including distribution requirements and restrictions on making it subject to open-source license obligations. VODKA's license and the eventual linkage/distribution model need review before packaging or publishing SDK-linked artifacts. This is not a legal compatibility determination.

## Next executable gate

Build an isolated Windows/D3D12 direct-NGX probe using the actual installed/pinned SDK/runtime: feature support + MFG limit query, real evaluate into owned output, GPU completion and separate output capture. Then attach the bounded resource adapter and selector. Until that succeeds, stock remains the only verified presentation implementation in source; no direct adapter is claimed implemented.
