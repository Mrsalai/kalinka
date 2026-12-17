# Experimental VIctory profile for VODKA

This Windows x64 source build combines VODKA 0.7.6 with selected scheduling changes from VIctory Bogdy. It has no measured FPS or loading-time result yet.

## Run

Build with the [Windows prerequisites](../README.md#build-from-source) and `scripts/build-release.ps1 -SkipInstaller`. Extract `dist/vodka-win64.zip` to a separate directory. Keep this build's executable, launcher and shaders together. The standard updater may replace the modified build with upstream VODKA.

Open Settings → Advanced → VIctory performance (experimental), then start Play. The default is off. Quit the game and turn the switch off for the baseline. The switch leaves the separate Lazy Pipeline Compilation preference unchanged. A direct runtime launch can opt in with `LARP_VICTORY_PERF=1`. The bundled launcher manages this value itself.

## Changes and limits

- With Lazy Pipeline Compilation enabled, every GPU can preload pipelines from prior draw history when the preload policy permits. With it disabled the profile leaves startup alone. Direct launches need `LARP_LAZY_PIPELINES=1` to opt in to lazy startup. An explicit `LARP_LAZY_DRAWN_REPLAY=0` still opts out of replay. A first visit to a scene can stall while a new pipeline is compiled. Prepare Shaders is unchanged.
- Radeon uses a higher temporary priority for the thread rewriting shared tables. The writer releases its locks before restoring the previous priority. Translator priority continues to follow the runtime settings.
- On Radeon, after publishing a read, a secondary reader can yield its time slice once while submission is pending. The scheduler lock is released first. The first reader and burst workers stay available. Pending completion waiters or queued high-priority reads prevent a yield. Scheduling delays can still reduce throughput.
- No changes to shader code, quality switches, graphics drivers, OS settings or save format. VODKA retains its automatic RAM and worker caps. This profile does not import VIctory shader packs, caches, launch scripts or binaries.

## Compare

Run identical settings, driver, save, camera route and frame cap with frame generation off. Keep the separate lazy option fixed between runs. On Radeon, turn lazy compilation off to isolate scheduling. Enable it on both runs to compare draw history replay. Record the first launch separately. Warm each mode once, then alternate modes for three measured runs each. Keep the cache intact. Save one launcher log per run. Check for `VIctory profile: enabled` on enabled runs.

Measure Play to controllable gameplay and time to `startup queue drained` separately. During a fixed route compare rendered FPS, hitch counts per minute (especially over 100 ms), `thin_wait_ms`, and visible texture or road pop-in. On non-AMD hardware only lazy startup with draw history is affected. Turn the profile off if new-area hitches or streaming delays increase.

## Source and notices

Base [skuza-oss/vodka 0f331e0](https://github.com/skuza-oss/vodka/tree/0f331e0875b1). Scheduling adapted from [ByBogdy/victory-bogdy v2.4.0](https://github.com/ByBogdy/victory-bogdy/tree/d38b4ba279039958d5be1d8ea7be567e1441edbe), by ByBogdy and contributors, under GPL-3.0. See the [scheduling attribution](VICTORY-NOTICE.md) and [license](../LICENSE). The relevant files are `crates/bogdy-gpu/src/list/thin.rs`, `crates/bogdy-hle/src/modules/dstorage.rs` and `scripts/ENV_AMD.ps1`. The startup policy here combines VODKA settings and differs from the original AMD script.
