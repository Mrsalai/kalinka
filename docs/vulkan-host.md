# The Vulkan host

VODKA can run the title on **Vulkan** instead of D3D12. The Vulkan host is `crates/larp-vk`, which implements the
D3D12 and DXGI interfaces the layer calls on Vulkan 1.3 (ported from upstream larp's Vulkan host), with the shader
translator writing SPIR-V instead of DXIL for it (`larp_shader::emit::Target::Spirv`) and `crates/larp-bind` saying
how a translated shader's bindings lie on Vulkan. Everything else is VODKA: the same `vodka.exe`, folders, settings
and `LARP_*` variables.

## Choosing the host: `LARP_HOST`

| `LARP_HOST` | Host |
|---|---|
| `d3d12` | The system's D3D12 (vkd3d-proton under Wine/Proton). |
| `vulkan` | The Vulkan host (larp-vk). |
| unset | `vodka run` chooses by the card (below); every other command (`translate`, `prepare-shaders`, tests) uses D3D12. |

Any other value warns and uses D3D12. The log's `host API:` line says which host a run took and why.

With `LARP_HOST` unset, `vodka run` takes:

- **D3D12 on NVIDIA** (and Intel, and every other non-AMD card), always. DLSS, DLSS ray reconstruction, DLSS frame
  generation, Streamline, Reflex, Frame Warp, XeSS and its frame generation are handed a D3D12 device and have no
  Vulkan path, so the NVIDIA experience stays exactly as before.
- **D3D12 under Wine/Proton** on every card: there D3D12 is vkd3d-proton, which is Vulkan already.
- **Vulkan on an AMD Radeon card on Windows** only where the run has everything the Vulkan host needs, else D3D12 with
  the reason in the log (`host API: D3D12 (an AMD card, but not on the Vulkan host: <why>; ...)`):
  - the card's Vulkan driver runs the host (`larp_vk::d3d12::runs_on`, asked of the adapter without making a device);
  - the replacement shaders' folder holds SPIR-V replacements (`<hash>.<stage>.spv`). VODKA's replacements (Radeon
    shadow and sunlight fixes among them) are DXIL today, so an AMD card stays on D3D12 by default and keeps them;
  - `LARP_FSR_PATH` is unset: FSR here is AMD's D3D12 FidelityFX runtime, which this build does not load on Vulkan.

`LARP_HOST=vulkan` takes the Vulkan host all the same, without those checks.

## What differs on the Vulkan host

- **Translations** are SPIR-V, made for the device's subgroup sizes (with the 32-lane retry on a device that runs both,
  as on D3D12). The shader cache keeps them as entries of their own (`shader.spv`, `shader-quad-mask.spv`, keyed with
  the largest and smallest subgroup size), so a D3D12 run and a Vulkan run sharing a cache folder never serve each
  other's entries; D3D12 entries' keys are unchanged.
- **Pipelines** are built by larp-vk's engine from per-stage libraries (`VK_EXT_graphics_pipeline_library`) and kept in
  its own folder under `cache\pipelines\` (`vulkan-*`), scoped by adapter and driver. The D3D12 blobs and the warm
  manifest are not read or written on Vulkan; the warm-up passes over pipelines whose compiled parts the engine already
  keeps. Listed graphics pipelines are queued in key order, which spreads shared libraries over the workers. AMD's cap
  of eight pipeline workers (for the D3D12 driver's compiler) does not apply, and the breakable-glass prepass that the
  D3D12 driver hangs on is kept.
- **The layer's own passes** (card copies' compare and fetch, the indirect-argument clamp, host ray tracing's five
  passes, the depth plane and present planes) are compiled to SPIR-V when larp-gpu is built (`crates/larp-gpu/build.rs`,
  with the Vulkan SDK's `dxc`, checked by `spirv-val`) from the same HLSL D3D12 compiles at run time
  (`crates/larp-gpu/src/hlsl/`). A build without DXC has no SPIR-V passes and says so at run time.
- **Off on the Vulkan host**, each said once in the log: DLSS and DLSS ray reconstruction, DLSS frame generation,
  Streamline, XeSS and XeSS frame generation, FidelityFX (FSR upscaling and frame generation; the title's own
  upscaling runs instead), NVIDIA Reflex through NVAPI, Frame Warp, Aftermath, PIX, the D3D12 debug layer, GPU-based
  validation and DRED settings, the NVIDIA DXCache trimmer, DLSS sharpening (RCAS/CAS), GPU detile (textures are
  detiled on the CPU, as with `LARP_GPU_DETILE=0`) and the opt-in heap scatter pass. Shader replacements are DXIL and
  are not applied; the programs they cover run as translated.
- **Unchanged:** `LARP_HEAP_DIRECT` (larp-vk reports GPU upload heaps where the card has host-visible device memory and
  falls back to the copy queue where not), submit-ahead and the thin lists, RT rehydrate pacing, mip-cap hysteresis and
  the background compaction worker (D3D12 Memory Allocator places and moves textures on larp-vk's device).

## Diagnostics

| Variable | Effect |
|---|---|
| `LARP_VK_VALIDATION=1` | The Khronos validation layer (the Vulkan SDK's) on the host's instance and device. The Vulkan counterpart of `LARP_D3D12_DEBUG`, which does nothing on Vulkan. Runtime only. |
| `LARP_VK_BREADCRUMBS` | What the host keeps of what its lists did, for the report of a lost device: unset or `0` off (the default: markers cost the card time every frame), `1` the commands, `args` with each draw's and dispatch's root arguments, `serial` also one command at a time in flight. A lost device is reported from `VK_EXT_device_fault` either way. Runtime only. |
| `LARP_VK_ROBUST=0` | larp-vk's robust buffer and image access off (D3D12's out-of-bounds rules). |
| `LARP_VK_ISOLATE=<hashes>` | larp-vk runs the draws and dispatches of these programs alone between full barriers, to find which one faults. |

A run under RenderDoc keeps its pipelines apart, as one under PIX does on D3D12.

`LARP_HOST` is part of the warm manifest's identity (it picks the backend and the pipeline store);
`LARP_VK_VALIDATION` and `LARP_VK_BREADCRUMBS` are runtime-only (`crates/larp-gpu/src/pipeline/manifest.rs`).

## Offline tools

- `vodka translate --spirv <path>` writes SPIR-V in place of DXIL (for a host of `LARP_HOST_MAX_WAVE` lanes, 64 unset);
  with `--validate` each module is checked by the Vulkan SDK's `spirv-val` (`VULKAN_SDK`). Replacements are not
  applied, as on the Vulkan host; `--pipelines` (D3D12 pipelines) is refused with `--spirv`.
- `LARP_HOST=vulkan vodka prepare-shaders <path>` warms the Vulkan host's SPIR-V cache entries. Its pipeline checks are
  D3D12's, so it translates only (as `--prepare-mode fast`); the Vulkan host's engine compiles and keeps its pipelines
  at run time.

## Linux / Proton

Under Wine/Proton the default host is D3D12 on every card: vkd3d-proton already runs D3D12 on Vulkan. `LARP_HOST=vulkan`
there goes through Wine's Vulkan (`winevulkan`) and has not been tested.

## Building

As usual, plus the [Vulkan SDK](https://vulkan.lunarg.com/) with `VULKAN_SDK` set (its `dxc` and `spirv-val` compile
and check the layer's own passes). `cargo test -p larp-gpu --lib shaders::` runs each SPIR-V pass on a real D3D12 device
and on the Vulkan host and compares the results; `cargo test -p larp-vk` runs larp-vk's own tests.
