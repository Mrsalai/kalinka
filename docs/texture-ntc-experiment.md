# Streamed-texture experiment

## Deferred NTC cache preparation

The launcher can configure an NTC-enabled core under Settings → Advanced →
Neural texture compression. Auto detects the NTC runtime, shader binaries, DXC
and helper scripts next to the core or in its parent folder. On reports missing
files; Off keeps native textures. The launcher also exposes the startup time
limit, startup worker count and in-game GPU threshold. Python with Pillow must
be available in `python/` beside the NTC bundle or on PATH; alternatively,
`VODKA_NTC_PYTHON` can name the Python executable.
The NTC cache remains separate from the shader cache and saved games.

Resident admission checks the actual D3D12 allocation sizes before allocating:
unknown or insufficient VRAM savings keep the native texture. An unpromoted
resident is retired after a short trial and retried later; a published proxy
keeps its resident data until the proxy and in-flight work release it. A
replacement temporarily holds both allocations, and retirement depends on
GPU and descriptor lifetime, so peak VRAM can still rise during the handoff.

The experimental capture and resident paths accept BC1, BC2, BC3, unsigned
BC4/BC5 and BC7 2D textures. Source formats are included in cache identities;
old BC1 entries remain compatible. Restoration reconstructs matching BC blocks
on the GPU; BC7 reconstruction uses mode 6 and requires visual quality checks.
Signed BC4/BC5 and HDR BC6H are not supported.

The opt-in hook preserves the original mip and snapshots eligible BC1 reads
to a bounded queue. A background worker detiles those reads and writes pending
mips to disk; the streaming thread never runs the encoder or waits for disk.
It still copies source bytes, so this is not guaranteed to be stutter-free.
If the queue is full or a read is too large, it skips capture. On a later
process launch, pending mips found when the worker starts are compressed in
the background, one at a time. Newly captured mips wait until another launch.
Compression can use GPU resources while the game runs. Failed jobs remain for
retry. Original game reads and BC1 uploads still happen. The opt-in resident
probe can render a verified cached chain, but it retains the BC1 texture and
does not reduce total CPU-to-GPU traffic or VRAM usage yet.

Install Pillow for the chosen Python, download NVIDIA RTXNTC's Windows binary
distribution, and set these variables before starting an experimental build:

```powershell
$env:VODKA_TEXTURE_NTC_BC1 = '1234abcd:42:1024:1024' # or '*' for every eligible BC1 texture
$env:VODKA_NTC_PYTHON = 'C:\path\to\python.exe'
$env:VODKA_NTC_HELPER = 'C:\path\to\vodka\tools\texture_ntc_roundtrip.py'
$env:VODKA_NTC_CLI = 'C:\path\to\ntc-cli.exe'
$env:VODKA_NTC_STEPS = '100' # optional; CUDA training steps
$env:VODKA_NTC_BPP = '2' # optional target bits per pixel
$env:VODKA_NTC_CACHE_DIR = 'C:\path\to\ntc-cache' # optional; default %LOCALAPPDATA%\Vodka\ntc-cache
```

Set all three executable paths: `VODKA_NTC_PYTHON`, `VODKA_NTC_HELPER`, and
`VODKA_NTC_CLI`. Compression requires an NVIDIA GPU with CUDA support. Pending
jobs and NTC files have no automatic size limit. Cache decisions are based on
per-mip file size; this preparation is not yet the chain-aware resident path.
The worker begins when the first matching mip is streamed; it cannot process
pending jobs if no eligible mip is encountered in that launch.

To reduce PCIe transfers, a later implementation must reuse pre-encoded NTC
assets and decode/transcode them on the game's GPU queue, replacing the BC1
upload. This prototype is not evidence of a transfer saving.

This opt-in research probe lists eligible BC1 streamed textures, captures one
texture's original BC1 mip rows, and can paint the same texture magenta. It
does not replace arbitrary images, bypass original reads, or
measure PCIe bytes. The vending-machine texture in the reference screenshot
has not yet been identified; it might not use BC1.

ViceHook's model list names `prop_am_vending_soda_01a`
(`0x8FE45C3C4DE4D871`) and `prop_am_vending_soda_02a`
(`0x2052FCB3317E1414`) as possible props. These model IDs are not the mip
file-path hash and index used by this probe. Neither model has been confirmed
as one of the machines in the reference image.

The code targets the mip interception path for the supported 1.0.2.1 game
image. It deliberately ignores CPU-readable textures, arrays, 3D textures,
multisampled textures, and non-BC1 formats. All switches are off by default.
Do not compare performance with this development build: target captures read
write-combined upload memory and perform synchronous disk writes; replacement
forces CPU detiling. Both are for identification and validation only.

## Identify a candidate

Build the test runner with `cargo build -p larp` and supply the normal runtime
dependencies beside the resulting executable, including `D3D12/D3D12Core.dll`.
Use an isolated copy of the player's data for testing. Avoid running another
game instance using the same cache. Set these in the test runner's environment:

```powershell
$env:VODKA_TEXTURE_LIST_BC1 = '1'
$env:LARP_LOG_FILE = 'C:\absolute\path\texture-list.log'
$env:LARP_SYNC_LOG = '1'
```

Navigate to the vending machine and look for `texture experiment: BC1
candidate` in the log. The output includes `path`, `index`, width, height and
mip count. These identify a candidate, not its semantic name; a candidate must
be captured and inspected to establish whether it is the vending machine.
The list is limited to 100 unique candidates per run.

## Capture and inspect one candidate

Create an empty capture directory outside the checkout and game folder. Restart
the runner with the candidate from the list, for example:

```powershell
$env:VODKA_TEXTURE_CAPTURE_BC1 = '1234abcd:42:1024:1024'
$env:VODKA_TEXTURE_CAPTURE_DIR = 'C:\absolute\path\texture-capture'
```

Each completed mip is saved as `mip-NN.bc1` with tightly packed BC1 block
rows. Files can be converted locally for identification, for example:

```powershell
python tools/texture_probe_bc1.py C:\absolute\path\texture-capture\mip-00.bc1 C:\absolute\path\mip-00.png --width 1024 --height 1024 --mip 0
```

Use the full-resolution dimensions from the candidate log even for a coarser
mip. The finest mip may not be requested or captured; inspect whichever mip
files exist. Captured game content stays on this machine.

## Validate replacement

Once the captured image has been identified, restart with its exact identity:

```powershell
$env:VODKA_TEXTURE_REPLACE_BC1 = '1234abcd:42:1024:1024'
```

The matching texture's streamed BC1 mips become solid magenta. Unmatched and
unsupported textures follow the normal path. Confirm the machine is visibly
magenta and check for the `replaced first streamed BC1 mip` log line. The
identity is build- and asset-dependent. If the machine is not magenta, no
replacement has been established.

## NTC follow-up

### D3D12 compatibility probe

`tools/ntc_d3d12_probe.cpp` is a standalone check that uses the NVIDIA SDK
headers and the matching `libntc.dll` to create a normal D3D12 device, obtain
the SDK's generic-int8 decompression pass and resident-sampling constants,
and create its compute pipeline. It also reports latent footprints and D3D12
allocation requirements. It does not dispatch that pipeline, hook Vodka,
upload an NTC texture, measure PCIe traffic, or exercise the game. Example
from an x64 Visual Studio developer command prompt:

```bat
cl /EHsc /std:c++17 /I C:\path\to\RTXNTC-Library\include tools\ntc_d3d12_probe.cpp /link d3d12.lib
ntc_d3d12_probe.exe C:\path\to\libntc.dll C:\path\to\cache\texture.ntc
```

On an RTX 3070 Ti, the probe made the D3D12 compute pipeline successfully.
For a 512x512 one-mip sample, its latent texture allocation was 131072 bytes,
the same as the BC1 texture allocation, with 9472 bytes of network weights
additional. Latent D3D12 upload footprint was 98132 bytes versus 131072 for
the BC1 mip; these are resource footprint estimates, not observed PCIe bytes,
and exclude weights and constants. Each cached NTC file currently represents
one game mip. Separate textures and weights for every mip can erase resident
memory savings, so these per-mip files must not be treated as one NTC mip
chain. A resident implementation needs a chain-aware representation, correct
LOD and filtering, and lifetime management for all referenced levels.

That earlier probe's footprints are not measurements of total game traffic.

`tools/texture_ntc_chain.py` prepares a single NTC texture set from contiguous
captured `mip-NN.bc1` files, retaining the game mip numbers in a JSON sidecar.
The first captured level becomes NTC mip 0; gaps are rejected, and no mip is
generated or resampled. The deferred batch worker uses this tool on a later
launch. Supplying `--asset hex-path:index` and `--game-build`
with the unmodified executable's 64-digit BLAKE3 also writes a `.vni` index:
it records the asset, dimensions, mip range, NTC checksum, and a checksum of
each source mip. With `VODKA_NTC_RESIDENT=1` and `VODKA_NTC_CHAIN_DIR` set,
the background detile worker indexes matching chains and verifies original
mips as they stream. Unverified, mismatched, or missing mips stay native. The
verified chains become eligible for the experimental resident path.

For the experimental resident cache, set `VODKA_NTC_RESIDENT=1`,
`VODKA_TEXTURE_NTC_BC1=*` (or one selected asset), `VODKA_NTC_BATCH_HELPER`
to `tools/texture_ntc_batch.py`, and `VODKA_NTC_CHAIN_HELPER` to
`tools/texture_ntc_chain.py`, in addition to the Python and NTC CLI paths.
Python needs Pillow. Captures are saved under `pending/<game-build-hash>`.
A later streamed read queues a flagged texture for conversion on a background
worker. The encoder waits for GPU headroom and asks Windows for idle GPU
priority before starting. Priority and utilization are scheduling hints, not
a guarantee of immediate preemption. Existing chains and incompressible
results are skipped; jobs remain available as additional mip levels arrive.

Before the first world start, the NTC build scans the previous candidate
journal in order and attempts conversions until the startup budget expires.
The banner shows candidates checked, conversions completed and time remaining.
The default is 360 seconds; `VODKA_NTC_STARTUP_SECONDS` sets the limit from 0
(disabled) to 900 seconds. `VODKA_NTC_STARTUP_LIMIT` optionally caps conversion
attempts; by default the time budget is the only limit. This pass can only
query textures recorded on earlier loads. Newly streamed textures are queued
as they are encountered. Loading uses up to 24 workers without a GPU usage
gate; `VODKA_NTC_STARTUP_WORKERS` can set this from 1 to 32. During play, the encoder pauses when NVML reports
GPU utilization at or above 75%, and resumes after three consecutive
one-second samples below 75%. `VODKA_NTC_GPU_THRESHOLD` sets this threshold
from 1 to 100 percent. GPU work already submitted may finish after the
process pauses; the utilization reading includes the encoder itself.

By default, a new NTC cache chain must save at least 8 KiB over its BC1 mip
data after counting the index and metadata. `VODKA_NTC_MIN_SAVINGS_KIB`
changes that threshold. Promotion to a resident-only proxy separately requires
at least 64 KiB of estimated allocation savings; set
`VODKA_NTC_MIN_VRAM_SAVINGS_KIB` to change it. These are conservative starting
points, and allocation savings are not a direct measurement of physical VRAM.

Normal pipeline compilation uses native shaders and upstream worker settings.
A verified resident chain can request an NTC shader and pipeline variant in
the background; native draws remain available while it is built. The supported
probe handles selected 2D pixel samples with point or linear filtering and wrap or
clamp addressing. Explicit-LOD samples branch between native and NTC results;
implicit-LOD samples still execute the native sample. When a verified chain and
an exclusively NTC-capable draw are ready, a background promotion can replace
the native resource with an unbacked descriptor-compatible proxy. Native
allocations remain alive until their old descriptors and GPU submissions retire.
Unsupported consumers request GPU reconstruction of the native mip chain and
are deferred while it is queued. Unknown heap accesses conservatively request
reconstruction of every proxy. These mechanisms are unvalidated and may cause
draws to be deferred or textures to be promoted and restored repeatedly.
For cache entries
with matching tiled-mip fingerprints, an experimental GPU pass reconstructs
BC1 and avoids staging the original mip to the GPU; other mips take the native
upload path. Version-1 cache indexes have no tiled fingerprints and continue
to use native uploads until a later capture builds a version-2 index. The
transcode output and its descriptor heaps are prepared on a bounded background
worker, and unused preparations expire. If preparation, fingerprint or GPU
headroom checks miss, the native upload proceeds immediately. Logs distinguish
avoided staging, NTC upload and both allocations. This path and any game
savings still require validation.

The runner logs native and NTC staging byte totals; these are CPU-visible
staging amounts and are not measurements of physical PCIe transfers. The test
profile also records a one-second NVML CSV of total card utilization, VRAM,
and GPU-to-host / host-to-GPU throughput. These card-wide counters include
other processes and should be compared over repeatable matched scenes.

`tools/ntc_resident_sample.hlsl` is a standalone
reference sampler that uses the NVIDIA headers and performs explicit bilinear
and trilinear filtering for wrap and clamp addressing. It compiles with a
current DXC and has been dispatched in a standalone D3D12 test. The linked
sampler does not implement anisotropy or other addressing modes.

The opt-in `ntc` build feature adds an SDK bridge and D3D12 resident-resource
staging code. Set `VODKA_NTC_SDK_INCLUDE` to the matching NVIDIA SDK's
`RTXNTC-Library/include` before building, and provide its `libntc.dll` for
runtime tests. The ignored `ntc::tests::prepares_resident_payload_and_preserves_mip_mapping`
test uses `VODKA_NTC_TEST_DLL`, `VODKA_NTC_TEST_INPUT`,
`VODKA_NTC_TEST_SHADER` (the DXIL compiled from the reference shader), and
`VODKA_NTC_TEST_LINKED_SHADER` (the generated and linked compute shader). It
uploads the prepared latents and weights, dispatches both samplers at a
fractional mip and checks their GPU readback. Live integration is experimental
and still needs validation in game.

The DXC integration has also been exercised as a proof: Vodka's DXIL writer
can produce a library that links to `tools/ntc_link_helper.hlsl`, and the
linked compute shader samples the resident resources through directly indexed
heaps and matches the reference sample on an RTX 3070 Ti. The linker is also
available in-process, and separate tests check that root and table bindings
survive linking. The new live routing and asynchronous variant selection have
not yet been validated in game.

An offline NVIDIA RTXNTC 0.10.1 beta CLI test successfully compressed a
synthetic 512x512 image and decompressed it using Vulkan on an RTX 3070 Ti.
The CLI's DX12 initialization failed with `0x887e0003` on this machine and
reported that experimental shader models were unavailable. This does not
prove that every fallback implementation is unavailable. Investigate a
compatible supported D3D12 integration before altering Windows settings.

Encode the captured vending-machine image, then compare the original and NTC
paths on the same requested mips. Count the bytes actually uploaded by each
path, GPU decode/transcode time, and whether the original asset read and upload
were skipped. NTC file size, synthetic decode timing, and the runner's
`copies_mb` are not measurements of this transfer saving. The GPU texture must
not be published until the decode and transcode commands have completed, and
failed or missing replacement content must fall back to the original.
