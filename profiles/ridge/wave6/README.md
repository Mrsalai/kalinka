# Ridge Wave6

Enable with `LARP_RIDGE_WAVE6=1` before launch. The default is off. This selection runs independently of `LARP_RIDGE_FINAL` at the final native compute PSO boundary. Cached translations are compared byte for byte with the two inputs. The host checks both interfaces, uses the selected bytes for its PSO cache key and retries original code if the driver rejects the new PSO. Existing shader cache entries remain unchanged. Compact bindings, replacements and retry paths bypass this selection.

The log reports `ridge_wave6 selected` once for each selected source and `ridge_wave6 source mismatch` once for each unexpected source. Selection precedes driver acceptance. Also check for `ridge_final PSO refused` before attributing timings.

| Native source | Group | Original group barriers | Optimized |
| --- | --- | ---: | ---: |
| be6ce5d849d51127 | 128×1×1 | 167 | 64 |
| 922e1d0ee1e19a85 | 128×1×1 | 143 | 60 |

Both modules emulate Wave64 with Wave32. The pass combines adjacent independent mask exchanges and assigns disjoint group-shared scratch locations to exchanges adjacent in the control-flow graph. A producer barrier remains for each exchange. The preceding read-completion barrier becomes redundant when the next store writes disjoint locations and the next producer barrier orders any later reuse. This assumes convergent barriers and private scratch, with no guest LDS aliases.

The group-shared array expands from 9 to 25 DWORDs. The wave assignment counter remains at index 4. Each mask uses four words indexed by physical wave, with its partner word for a paired exchange in a separate range. Mask banks use 0–3 plus 9–12, or 13–16 plus 17–20. Predicate reductions use 5–8 or 21–24.

## Reproduction

Use Node 24, Windows SDK 10.0.26100.0 DXC and the profile assembler from `../tools/dxil.cpp`. From the repository root run `node profiles/ridge/wave6/generate.cjs`. The generator pins the input digest, checks lane addressing and read/write conflicts along control-flow edges, validates the assembled output and verifies an exact rebuild of each shipped variant. Outputs go to the build tree. The Rust test filter is `ridge_wave6` in `larp-gpu`.

The counts are static. GPU timing and image parity require a separate comparison.

## Optional shadow shortcuts

Set `LARP_RIDGE_WAVE6=1` and `LARP_RIDGE_SKIP6=1` before launch to enable the two `.skip.dxil` variants. Keep Wave6 enabled with `LARP_RIDGE_SKIP6=0` for the previous profile. Skip6 alone has no effect. This changes the final compute PSO bytecode and cache key. It does not change the native translation cache.

The host still checks the exact native container on every lookup. On the first accepted program it verifies BLAKE3 pins for the native, Wave6 and shortcut modules and compares the shortcut interface against Wave6. A failed shortcut check keeps the previous Wave6 selection. The existing native retry handles driver rejection. Look for `ridge_skip6 selected` with each hash after `ridge_wave6 selected`, and check for subsequent PSO refusal.

Each shader processes two adjacent pixels per lane. Four existing group votes gate paths which previously preserved register contents through long inactive regions. The first skip rejoins with 53 or 57 live values. Three nested skips for the second pixel share one merge with six live values. Each vote reads the OR of four words after a group barrier. A zero result means no lane of any of the four physical waves needs this path. All lanes take the same new branch. No lane-local decision can bypass a barrier. The original wave width, group size, texture sampling and arithmetic on the full paths are preserved.

Run `node profiles/ridge/wave6/generate-skip.cjs` after the original generator. It pins the Wave6 SHA256 inputs, checks vote and ballot layouts, follows inactive SSA values through selects, equal phi inputs and bitcasts, and checks for external stores. The first region also uses a known-empty ballot to exclude the loop entry. The generator validates each rebuilt module, verifies its instruction round-trip and compares its bytes to the checked-in variant. These rules apply only to the pinned graphs and private scratch layout of Wave6.

Both variants ran on an RTX 5070 with synthetic 512×512 inputs and distinct output buffers. Across 4320 alternating timestamp pairs including identical-program controls, 108 end-of-series comparisons found no differing words in the two output textures or tile buffer. Synthetic depth and material distributions do not establish image parity or the frequency of empty groups during gameplay. When every region is needed the additional branches can cost time.

## Device smoke test

This ignored test requires a hardware D3D12 adapter with the matching Wave32 translation mode and a private copy of the pipeline replay data. It creates PSOs without submitting gameplay work. It checks which alternate CBV PSOs were built, logs each stage's resolved descriptor type and observes Wave admission plus retry status.

Use a separate process and a fresh temporary directory. Copy the two replay files `created-shaders.bin` and `created-pipelines.bin` into `cache/pipelines`, create `cache/shaders` and copy the matching replacement folder to `shader-replace`. Put an empty marker `.ridge6-smoke` in the temporary root. Never use hard links or junctions to live caches. Existing matching shader entries may be copied, otherwise the test translates missing modules.

Set `LARP_RIDGE6_SMOKE_DIR` to this temporary root, `LARP_CACHE_DIR` to its cache subdirectory, `LARP_SHADER_REPLACE` to the copied folder and `LARP_RIDGE_REPORT` to a temporary logs directory. Use the fixed translation flags of `profiles/ridge/play-ridge.cmd`, with `LARP_RIDGE_BIND=3`, `LARP_RIDGE_DISPATCH=1`, `LARP_RIDGE_WAVE6=1`, `LARP_RIDGE_CBV6=1`, `LARP_RIDGE_VIS6=1`. Set `LARP_RIDGE_SKIP6=1` when testing shortcuts. Leave WARP off.

```
cargo test --offline -p larp-gpu --lib pipeline::ridge6_device_test::ridge_hardware -- --ignored --exact --nocapture --test-threads=1
```

The test replays one recorded state per distinct shader combination. A single alternate PSO can promote only one stage, so multiple eligible stages in one pipeline may yield an unarmed stage. Successful creation does not establish a draw-time descriptor match or a performance improvement.
