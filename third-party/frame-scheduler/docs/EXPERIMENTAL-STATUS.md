# Experimental direct NGX integration — work in progress

This branch contains source work, not a verified playable scheduler release.
The stock presentation mode remains the default. Do not treat a successful
cross-build or portable test as evidence of correct NVIDIA generation or gameplay.

## Implemented source

- An isolated Windows direct-NGX diagnostic under `tools/direct-ngx-probe`.
- A direct generation module sharing VODKA's existing NGX lifecycle.
- An opt-in presentation producer/worker and bounded image leases.
- A C ABI and Rust facade around the existing vendored C++ selector/buffer.
- Host routing intended to separate custom presentation from Streamline.

## Verification boundary and open work

The portable core and C++/Rust bridge tests have executed successfully, including
core sanitizer checks. The isolated probe has cross-linked as a Windows executable.
No actual Windows/NVIDIA generation, readback, presentation or gameplay run has
been performed. There is no measured FPS, visual-quality or input-latency result.

Safety review and integration verification remain incomplete. Known items to
resolve include the diagnostic's NGX-versus-resource teardown order, retained
initialization-pointer lifetime, and the direct integration's SDK parameter and
camera/subrectangle contracts. Verify exclusive ownership under resize, capture,
menu/reset, backend changes, occlusion and shutdown before recommending playtests.
A final application link and independent runtime-adapter review are still required.

The startup opt-in is `LARP_FRAME_SCHEDULER=direct-ngx`; this is a development
switch, not a recommendation to use the unfinished path. Remove it and restart
for normal presentation. Timing controls in the experimental worker describe
host-arrival content-time proxies and fixed buffering, not measured input latency.
Do not change existing graphics/upscaling settings to manufacture a performance win.

No proprietary NVIDIA libraries, SDK headers, game assets, personal settings or
build outputs are included in this source change.
