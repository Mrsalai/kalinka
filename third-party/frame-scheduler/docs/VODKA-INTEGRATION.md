# VODKA presentation capability gate

**Follow-up: documented direct output route found.** The wrapper limitation below remains true, but [NVIDIA's direct NGX DLSS-FG API](DIRECT-NGX-DLSSG.md) accepts application-owned generated output textures and explicitly leaves pacing/presentation to the application. That is the selected implementation candidate. The original API-discovery blocker is resolved; direct-backend implementation and GPU validation are still outstanding.

## Scope and evidence

Static inspection of VODKA revision `4e9d3503285424ba413d0558dac0c0e3a2a3c9a2`, branch `feat/frame-buffer-integration`. This document does not implement a runtime adapter or establish GPU correctness/performance. Source anchors below refer to that revision.

The reusable C++ core selects timing metadata. It cannot retain a GPU texture, infer completion from a CPU timestamp, or take ownership of a vendor's presentation queue.

## Actual DLSS path

1. `crates/larp-gpu/src/dlssfg.rs::dispatched` (740–820) copies depth and motion vectors into application-owned textures on the recording command list, retains them through `HostList::hold`, captures camera/reset information and publishes by command-list identity. These are generation **inputs**, not generated candidates.
2. `dlssfg.rs::submitted` (913–933) moves submitted-list inputs to the next-present slot. A submitted input is not a completed/displayable generated image.
3. `crates/larp-gpu/src/host.rs::Host::present` (17800–18108) locks `self.presenter`, handles resize, chooses the scene, and calls `dlssfg::present` before its copy/composition and DXGI Present.
4. `dlssfg.rs::present` routes DLSS to `streamline_frame` (1937–1939). `streamline_frame` (2284–2703) matches the Reflex frame token, sets camera constants, prepares HUD-less colour, tags inputs and sets DLSS-G options. On the DLSS path it returns **false**: this does not mean generation failed; the host must still execute the ordinary copy/composition/Present path.
5. `streamline.rs::upgrade_factory` is used by `Host::presenter` (host.rs:18135–18140) before swap-chain creation. `Host::present` calls `p.swap_chain.Present` (18094), which is the Streamline proxy when initialization succeeded. Streamline owns the internal real/generated presentation schedule. There is no application call to the portable selector on this route.

`streamline.rs::Api` (317–327) exposes options/state, constants/tags, interface upgrade and Reflex calls. It exposes no generated-texture publication callback. `DlssgState` (277–289) contains presentation counts, capability and input-processing synchronization fields, not a list of generated textures or per-candidate output fences. `streamline_frame` requests zero generated textures from `pictures_for` for DLSS (2397); its kept/HUD-less picture must not be mistaken for a DLSS output image.

### Capability decision

| Required capability | Current DLSS integration |
| --- | --- |
| Access real scene and generation inputs | Yes, source-proven |
| Access each generated texture | Not exposed by this wrapper |
| Generated candidate pair/index/content timestamp | Not exposed |
| Completion fence and ownership lease per generated candidate | Not exposed |
| Application exclusively owns generated-image presentation | No: Streamline proxy/pacer owns it |
| Aggregate DLSS presentation state | Yes, not per-image/display-time evidence |

**Do not connect the portable selector to the current DLSS Present call.** Sleeping or dropping real host frames before that call would not select among DLSS-generated candidates, and could disturb input/token/history pairing. Starting another presentation thread would compete with the existing owner. This is a limitation of the inspected integration; it is not proof that every NVIDIA integration/API forbids custom ownership.

## Resource and lock contracts

- `dlssfg.rs::Presenting::run_if` (1442–1502) selects a completed own command list, submits it and signals a private fence. `retire` and `reap` (1506–1507, 1404–1413) retain objects until this application's work completes. `streamline_frame` retains HUD-less/input copies and applicable scene/warp resources (2519–2529). These private input-copy fences do not constitute generated-output completion or scanout fences.
- `streamline.rs::tag` uses `ONLY_VALID_NOW` for resource tagging (1018–1072). A future zero-copy/cross-queue input design must explicitly honor the SDK's input-processing fence semantics instead of inheriting the existing copy-list lifetime assumption.
- `Host::present` holds `self.presenter` from 17845 through the host Present call. Do not add scheduler waits here. Static scope is established; actual contention and render-thread blocking incidence have not been measured.
- FSR holds its separate `PRESENTING` mutex through `catch_up`'s wait and `show`'s Present (`dlssfg.rs`:1636–1644, 1569–1586). Its worker `pacer` uses the same owner (2741–2767). A custom adapter requires a deliberate ownership handoff/refactor, not reuse of that loop as an additional pacer.
- Resize currently settles host work before `dlssfg::before_resize`; the latter locks both owners, preflights their fences, cancels queued pictures, releases images and disables/reset Streamline options (host.rs:17871–17883; dlssfg.rs:2708–2737). Preserve that transaction and add timeline reset/retirement before any future custom queue can survive a resize.

## FSR comparison, not a change of target

`dlssfg.rs::pictures_for` allocates `Pictures.kept` and explicit generated textures; `present` supplies `pictures.generated[0]` to `fsrfg::Context::generate` (2027–2100). `Presenting::show` selects `Shown::Kept` or `Shown::Generated(i)` (1512–1517). Thus FSR is a plausible first application-owned adapter for validating the universal selector. It still needs bounded multi-interval resources, GPU completion/publication, scheduler-only presentation ownership, lock-scope changes, stock rollback, and hardware tests. No FSR switch is made or implied by this report. FSR's multiplier limits cannot stand in for DLSS multi-frame support.

## NVIDIA guide cross-check

Inspected the upstream `main` DLSS-G programming guide, retrieved from:

https://raw.githubusercontent.com/NVIDIA-RTX/Streamline/main/docs/ProgrammingGuideDLSS_G.md

Retrieved document SHA-256: `5e323485c64e7142c5622c7771644c268f7a366b379f4d276e99b426ebee5282`.

This is a moving vendor reference, **not** verification of VODKA's installed SDK/runtime, driver or binary compatibility. The Rust wrapper declares SDK 2.14.16; the installed DLL version and test GPU have not been verified.

- Introduction and section 13.1 describe proxy interception and the asynchronous Streamline pacer. Section 13 says the host real frame is always presented while interpolated output can be dropped. Aggregate `numFramesActuallyPresented` is not per-image access or displayed timestamp evidence.
- Section 15.1 distinguishes the plugin's input-processing fence from application queue completion. It does not expose an output-candidate lease.
- Section 6.3 documents **vendor-controlled Dynamic MFG**, gated by `bIsDynamicMFGSupported`, with `dynamicTargetFrameRate` and Reflex limiter interaction. That could be a distinct DLSS-only experiment, but it is not this project's nearest-content-time selector or optional image buffer. VODKA currently sets fixed on/off mode and a zero dynamic target (`streamline.rs::dlssg`, 1095–1155); declaring the dynamic fields in an ABI structure does not enable the feature.
- Section 13.1 recommends FrameView `MsBetweenDisplayChange` for display cadence rather than relying on host Present timings. No live capture was made here.

## Next implementation gate

For the requested custom **DLSS** scheduler, first establish a documented, supported output-image acquisition and presentation-ownership route for the selected runtime. Required proof: real/generated texture identity and interpolation position; immutable ownership lease; output-ready fence; explicit retirement/reuse rules; ability to disable the vendor pacer without disabling needed generation; stock rollback; resize/reset behavior. If unavailable, record DLSS custom selection as unsupported and continue universal replay work rather than shipping a competing pacer.

Separate alternative: implement an opt-in, runtime-capability-checked vendor Dynamic MFG experiment that leaves Streamline in control. This changes the experiment and must not be labeled implementation of the portable selector. A different generation backend is also a scope decision, not an automatic substitution.

## Verification

- Existing imported normal suite: 75,658 assertions, percentile boundary regressions and one synthetic replay test passed during session setup.
- Reran `python3 third-party/frame-scheduler/tools/test_core.py --sanitize`: same checks passed, process exit 0.
- No runtime Rust/renderer/config/Cargo changes, new scheduler thread or modified DLSS/Reflex/resolution settings.
- `rustc`, `cargo` and the MinGW GCC command were not on this session's PATH. No Windows runtime build or GPU/game execution performed. Linux `/dev/dri` presence is not a D3D12/DLSS validation host.
- S02/S03 have a static source map; S01 stock execution, S04 captured candidate pair, S05 measured lock/Present timings, and all live integration acceptance checks remain open.
