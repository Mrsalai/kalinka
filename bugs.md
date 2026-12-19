# Bug Report — vodka `fix/linux-multi-gpu-primary` (launcher Linux multi-GPU hardware report, PR #4046) — 2026-12-17

## Summary
- Critical: 0 open, 0 fixed
- Intermediate: 1 open, 0 fixed
- Normal: 2 open, 0 fixed

Scope: `launcher/src-tauri/src/platform/linux/hardware.rs` (new on the branch, vs `main`), plus the two cross-file consumers that read its output (`platform/linux/checks.rs`, `diagnostics.rs`). Audit was static only; the branch's tests were run separately (11 hardware tests + full suite with a clean `HOME`: 292 passed, 2 pre-existing `profiles` failures).

## 🔴 Critical

None.

## 🟡 Intermediate

### BUG-001: AMD APU without `hwmon/*/in1_input` is classified as Discrete, re-enabling the VRAM-only fallback the patch is meant to replace
- **File:** launcher/src-tauri/src/platform/linux/hardware.rs:40 (with :31-34)
- **Issue:** For a `1002` card the code returns `Kind::Integrated` only when a `<hwmonN>/in1_input` file is found; when the `hwmon` directory exists with entries but none carry `in1_input`, it returns `Kind::Discrete` (:40). The comment calls this the fastfetch heuristic, but the heuristic only tells apart "hwmon exists + in1_input" (APU) from "hwmon exists without in1_input" (dGPU); an AMD iGPU whose kernel exposes hwmon nodes without the northbridge voltage node (older kernels, some OEM APU firmware, or a `radeon`-driven APU whose hwmon lacks it) is then reported as Discrete. In a hybrid AMD system where both cards are "Discrete", `primary()` falls to the VRAM-leader rule and can again pick the APU whose BIOS carve-out is larger than the dGPU — the exact failure the patch exists to fix. Also, the `radeon` driver branch is not handled at all: `read_dir(hwmon)` failing returns `Unknown`, which is safe, but a radeon card with any hwmon entry lands in the same ambiguous case.
- **Trigger:** Hybrid AMD host where the APU's `hwmon/*/` has no `in1_input` file (or the dGPU's hwmon has one, unlikely). Both cards report `Kind::Discrete`; if the APU's `mem_info_vram_total` is the unique largest, it becomes the reported GPU.
- **Impact:** Wrong GPU reported on a subset of AMD APU systems; the launcher then builds settings/plans against the integrated adapter.
- **Suggested Fix:** Treat "hwmon present but no `in1_input`" as `Kind::Unknown` (or only `Discrete` when `boot_vga`/a `hwmon` entry is paired with another positive signal), so an ambiguous AMD card cannot win by being counted as Discrete. `Unknown` already degrades to the safe all-cards listing when no discrete card is identified.
- **Confidence:** Needs Verification — depends on which kernels/APUs omit `in1_input`; this host's APU has it (`hwmon3/in1_input` exists).
- **Status:** Fixed in `fix/linux-multi-gpu-primary` (`vodka-gpu` branch, commit `0b35f57`, PR #4046): an AMD card whose hwmon has no `in1_input` and no discrete-only fan/power/pwm node is now `Kind::Unknown`, so it can no longer win as Discrete; an ambiguous AMD system falls back to listing all cards.

## 🟢 Normal

### BUG-002: GPU check line says "N adapter(s)" but shows only the primary label, dropping the other cards
- **File:** launcher/src-tauri/src/platform/linux/checks.rs:54-58
- **Issue:** `run_checks` formats `"{} adapter(s): {}"` with the full card count and `hw.gpu`, which on the new branch is only the primary card's label when one was singled out; the other cards live in `additional_adapters` and are not shown here (they are only printed by diagnostics.rs:217). The detail also keeps "Guest selection unverified." even though a primary was chosen.
- **Trigger:** Any multi-GPU Linux machine where `primary()` returns `Some(index)`.
- **Impact:** The check reports e.g. "2 adapter(s): card1 PCI 1002:7550." — one adapter shown for a count of two; a user can't see which card was set aside.
- **Suggested Fix:** Build the detail from the primary plus `additional_adapters` (or, when `count > 1`, note the others as "additional"); reword the trailing note to say the guest's chosen adapter is not confirmed by the launcher.
- **Status:** Fixed in `fix/linux-multi-gpu-primary` (`vodka-gpu` branch, commit `0b35f57`, PR #4046): the check line now lists the primary and the `additional_adapters` (reworded trailing note).

### BUG-003: Additional adapter without known VRAM is reported as "VRAM (MiB): 0" rather than unknown
- **File:** launcher/src-tauri/src/platform/linux/hardware.rs:183 and launcher/src-tauri/src/diagnostics.rs:221
- **Issue:** `AdditionalAdapter.vram_bytes` is a plain `usize`; an NVIDIA card whose `nvidia-smi` lookup failed (or an Intel iGPU with no `mem_info_vram_total`) gets `unwrap_or_default()` = 0. `diagnostics.rs:221` then prints `VRAM (MiB): 0` for it, which reads as "this GPU has no memory" instead of "unknown".
- **Trigger:** Hybrid NVIDIA laptop where `/proc/driver/nvidia/version` exists but `/usr/bin/nvidia-smi` is absent or times out (the new `probe()` branch runs it but can get no rows), with the AMD iGPU then listed as an additional adapter.
- **Impact:** Misleading diagnostics output for the additional card (cosmetic; does not affect the primary adapter's `vram_bytes`, which stays `None`).
- **Suggested Fix:** Either change `AdditionalAdapter.vram_bytes` to `Option<usize>` (touches Windows hardware.rs and JSON consumers) or render 0 as unknown in `stamp` when the adapter is an additional one; the smallest safe change is the diagnostics formatter.
- **Confidence:** Needs Verification — `AdditionalAdapter` is serialized into launcher state, so check the frontend before changing the type.
- **Status:** Fixed in `fix/linux-multi-gpu-primary` (`vodka-gpu` branch, commit `0b35f57`, PR #4046): diagnostics renders a 0 `vram_bytes` additional adapter as unknown, not `VRAM (MiB): 0`.

---

# Audit: larp-gpu core (2026-12-17, static) — BUG-F1..F5

| ID | Severity | File | Issue | Fix |
|----|----------|------|-------|-----|
| F1 | Intermediate | crates/larp-gpu/src/list.rs:2294 | `offset + at.len() as u64 * 8 > size` unchecked add/mul on guest `offset`; overflow bypasses bounds check then raw pointer write at :2301 | `checked_add`/`checked_mul`, return if overflow or > size |
| F2 | Intermediate | crates/larp-gpu/src/list.rs:2314 | fallback resolve_queries: `offset + u64::from(count) * bytes > size` unchecked; `PIPELINE_STATISTICS` bytes=88; write at :2321 | checked arithmetic for count*bytes and offset+total |
| F3 | Intermediate | crates/larp-gpu/src/draw.rs:11976 | `u64::from(first + count) * stride` unchecked u32 add + mul; `v.address + u64::from(first) * stride` (:11973) and `list.scratch(rects * 6 * stride)` (:11988) unchecked | checked/saturating; reject draw on overflow or > v.size |
| F4 | Normal | crates/larp-gpu/src/resource.rs:692 (+ list.rs:1774) | `host_rows()` and `read_back()` `pitch * lines`, `pitch*(rows-1)+row` unchecked; large guest dims wrap size small while rows stays large; copy loop list.rs:9218 | checked arithmetic; return None/Err on overflow; validate size covers rows lines |
| F5 | Normal (needs verify) | crates/larp-gpu/src/descriptor/host.rs:3254 | `buffer_range()` `base + buffer.FirstElement * element` and `NumElements * element` unchecked | `checked_mul`/`checked_add`, return None on overflow |

Audit confidence: F1–F4 High on the unchecked arithmetic, reachability depends on guest input; F5 Needs Verification (caller pre-validation unknown). All static-only, no runtime repro. F1–F5 fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted).

---

# Audit: pipeline/dlss quad-mask + shader bitcode emit + launcher (2026-12-17)

## BUG-G1 (Intermediate) Quad-mask graphics pipeline reports stale sample mask
- **File:** `crates/larp-gpu/src/pipeline/host.rs:2067` (variant path `:1873`, `:1948`)
- **Issue:** For a `quad` variant, the PSO is built with `sample_mask = u32::MAX`, but `HostPipeline.sample_mask` stores `g.sample_mask` (the title's mask). `draw.rs:quad_class_of` compares against `p.sample_mask`, so draws are misclassified.
- **Fix:** Store the variant's effective `sample_mask` in `HostPipeline.sample_mask`.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `HostPipeline.sample_mask` stores the variant effective mask.

## BUG-G2 (Intermediate) Quad-mask mesh pipeline reports stale sample mask
- **File:** `crates/larp-gpu/src/pipeline/host.rs:1914` (call at `:1890`)
- **Issue:** Same as G1 for the mesh-pipeline return path: `mesh_pipeline(..., sample_mask, ...)` gets the effective mask, but `HostPipeline.sample_mask: g.sample_mask`.
- **Fix:** Use the `sample_mask` parameter in `HostPipeline.sample_mask`.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): mesh path stores the effective `sample_mask`.

## BUG-D1 (Critical) Named metadata operands emitted with 0-based IDs
- **File:** `crates/larp-shader/src/emit/bitcode.rs:2229` (compare `:2221`)
- **Issue:** `MdDef::Node` operands are `u64::from(m.0) + 1` (LLVM metadata IDs are 1-based; 0 = null), but `named_md` records emit `u64::from(m.0)` with no `+1`, so every `dx.resources`/`dx.entryPoints`/`dx.shaderModel`/`dx.viewIdState`/`dx.version`/`dx.valver`/`llvm.ident` reference is shifted by one and index 0 becomes null.
- **Fix:** `r.extend(nodes.iter().map(|m| u64::from(m.0) + 1));`
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): named-md operand IDs are `m.0 + 1`.

## BUG-D2 (Intermediate, needs verify) `float_bounds` clamps any int width >= 32 to 32-bit
- **File:** `crates/larp-shader/src/emit/bitcode.rs:776` (also `:792` SiToFp)
- **Issue:** `if bits >= 32 { ...32-bit bounds... }` bounds `i64`/`u64` casts as 32-bit; unsound range proofs (`bitcode/opt.rs` min-positive/nonzero/finite/range checks) can rewrite arithmetic under invalid assumptions.
- **Fix:** Handle exact widths (32/64) and return `None` for unsupported widths. Verify reachability from input DXIL.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `float_bounds` handles exact widths and rejects unsupported ones.

## BUG-A1 (Intermediate) Stale custom `game_file` wins after switching back to default directory
- **File:** `launcher/src-tauri/src/platform/linux/runner.rs:125` (also `:162-164`, `:239-243`)
- **Issue:** `Environment::selected_game` uses `game_file` whenever `game_file.parent() == paths.game_dir` without checking existence or that it is the default `GAME_EXE`; `LaunchContext::resolve` only writes `c.linux.game_file` when the file name differs from `GAME_EXE`, so switching back to the default never clears the old value; a deleted/renamed custom exe keeps failing or launching the wrong exe. `prepare()` duplicates the same logic.
- **Fix:** Validate `game_file` existence/extension in `selected_game` with fallback to `game_dir`; clear `c.linux.game_file` in `resolve` when the resolved path is the default `GAME_EXE`; keep `prepare()` consistent.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `selected_game` validates the custom file and falls back; stale `game_file` cleared for default.

## BUG-A2 (Intermediate) Recommended settings reports success after a failed settings write
- **File:** `launcher/src/pages/system.ts:368` (`applySetupFix('preset')`)
- **Issue:** `saveTitleSetting('texture_detail', ...)` is followed by `await flushSettingWrites(...)`, which swallows `save_settings` failures and resolves; line 371 then unconditionally records "Recommended settings applied." and returns true. `saveConfig` failures in the same function reject, so semantics differ.
- **Fix:** Detect failure (e.g. `state.lastSaveFailure` before/after, or make `flushSettingWrites` reject/return status) and throw / return false from `applySetupFix`.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): a failed settings write no longer reports "Recommended settings applied.".

# Audit: larp-game prompts + apps/larp rain (2026-12-17)

## BUG-C1 (Intermediate) Unbounded leaked movie buffers after cache cap
- **File:** `crates/larp-game/src/prompts/hook.rs:589`
- **Issue:** `own_movie()` does `Box::leak(original.into())` before checking `own.len() < MOST_DRAWN` (8) and before storing in the cache. Past 8 distinct movies, each request for an uncached movie leaks another copy and is never cached.
- **Trigger:** >8 distinct own-icon movies (called from `:556`), or repeated requests after the cache is full.
- **Fix:** Check capacity/insert before leaking, or return a non-static slice for uncached entries; never leak when the cache is full.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): capacity check precedes the leak.

## BUG-C2 (Intermediate) Rain presets mutated before FX override ownership is checked
- **File:** `apps/larp/src/rain.rs:516`
- **Issue:** `State::update` writes rainy presets into the weather table and sets `self.patches = wanted` (487–516), then checks whether `RAIN_FX_OVERRIDE` can be acquired (521–529). If the current FX value is not the finite negative sentinel, it returns early while leaving preset patches installed.
- **Trigger:** `LARP_RAIN_FIX=1` with a rainy remap while the game/another mod has set `RAIN_FX_OVERRIDE` to a finite non-negative value.
- **Fix:** Check/establish ownership of `RAIN_FX_OVERRIDE` before applying preset patches, or roll back patches and `self.patches` on the early return at 528.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): FX-override ownership is checked before preset patches are applied.

## BUG-C3 (Intermediate, needs verify) Cached memory permissions go stale across reprotect/remap
- **File:** `apps/larp/src/rain.rs:147` (cache at 119, invalidation at 683-687)
- **Issue:** `MappedCache` stores `VirtualQuery` results (`base`, `end`, `writable`) and ORs writability; re-queried only when `WEATHER_TYPES_PTR`/`atmos_preset_mgr_ptr` changes. If pages are reprotected/committed/decommitted under the same root pointers, `check()` can authorize writes through a stale mapping.
- **Trigger:** In-place weather table rebuild or protection change while cached roots stay equal.
- **Impact:** Possible access violation/crash or stale denial of writes.
- **Fix:** Re-validate cached regions when roots/allocation state change, or verify permissions on write; don't merge writability across queries without invalidating.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): cached regions are re-validated instead of trusting stale `VirtualQuery` results.

# Audit: larp-shader gfx10 fields/ir/resource (2026-12-17)

## BUG-E1 (Critical) Negative FLAT/GLOBAL offsets decode as positive
- **File:** `crates/larp-shader/src/gfx10/fields.rs:408`
- **Issue:** `Encoding::Flat => (w0 & 0x7FF) as i16` doesn't sign-extend and drops bit 11, unlike Global/Scratch (`((w0 << 4) as i16) >> 4`). A 12-bit negative offset like `0xFFC` (-4) decodes as +2044; offsets with bit 11 set lose it.
- **Trigger:** Any `flat_load_*`/`flat_store_*`/`flat_atomic_*` with negative or >=2048 immediate offset.
- **Fix:** `Encoding::Flat => ((w0 << 4) as i16) >> 4`.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): FLAT offsets sign-extend 12-bit (`((w0 << 4) as i16) >> 4`).

## BUG-E2 (Intermediate) Unspill logic excludes SGPR s105
- **File:** `crates/larp-shader/src/ir.rs:305` (also `:457`, `:494`)
- **Issue:** Valid SGPR codes are 0..=105, but `parked` only matches `v_writelane_b32`/`v_readlane_b32` with scalar code `< 105`, and free-code lists use `(0..105)`/`(0..104)`. s105 / s[104:105] can't be parked/allocated.
- **Trigger:** Compiler parks a scalar in s105, or tight program needs s105 for spill codes.
- **Fix:** Use inclusive 106 bound (`code <= 105`, `0..106`, `0..=105`, pair through 105), keeping 106+ excluded.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): SGPR bounds are inclusive of s105.

## BUG-E3 (Intermediate) `writes_scc` misses SOP1 `s_ff0*`/`s_ff1*`/`s_flbit*`
- **File:** `crates/larp-shader/src/ir.rs:2486` (opcodes at `gfx10/opcodes.rs:127-134`)
- **Issue:** `writes_scc` omits `ff0`, `ff1`, `flbit` stems even though those SOP1 instructions write SCC; later SCC reads resolve to stale values.
- **Trigger:** `s_cbranch_scc0/1`, `s_cselect`, `s_cmov` after `s_ff0`/`s_ff1`/`s_flbit`.
- **Fix:** Add `"ff0"`, `"ff1"`, `"flbit"` to the SOP1 stem list.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `writes_scc` covers `ff0`/`ff1`/`flbit`.

## BUG-E4 (Intermediate, needs verify) `scalar_copies` silently drops unmodeled sources
- **File:** `crates/larp-shader/src/resource.rs:2287` (`lane_copies` at `:2222`)
- **Issue:** Missing defs, non-VALU/non-mov/cndmask insts (`:2306-2312`) and constants (`:2323`) are silently skipped while returning true; `lane_copies` can conclude a descriptor when only one arm is a matching `s_load_*`.
- **Trigger:** Per-lane descriptor selected by `v_cndmask_b32`/phi between a loaded descriptor and a constant/computed one.
- **Fix:** Track constants/non-copy defs as distinct terms and fail `lane_copies` unless all reachable sources are loads from the same constant address.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `scalar_copies`/`lane_copies` track constants and non-copy defs.

## BUG-E5 (Normal, needs verify) VOP3P dot-product ops get a spurious third source
- **File:** `crates/larp-shader/src/gfx10/fields.rs:545` (opcodes at `opcodes.rs:798-803`)
- **Issue:** Two-source VOP3P reduction only covers `v_pk_*` without `_fma_`/`_mad_`; `v_dot2_*`/`v_dot4_*`/`v_dot8_*` count as 3-source, decoding an unused 9-bit field as an operand.
- **Trigger:** `v_dot2_f32_f16`, `v_dot2_i32_i16`, `v_dot2_u32_u16`, `v_dot4_i32_i8`, `v_dot4_u32_u8`, `v_dot8_u32_u4`.
- **Fix:** Include `name.starts_with("v_dot")` in the 2-source branch.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): `v_dot*` are treated as 2-source VOP3P.

# Audit: larp-gpu texture alias (2026-12-17)

## BUG-H1 (Intermediate) Staged alias copy skips pending title barrier flush
- **File:** `crates/larp-gpu/src/texture.rs:375` (compare Direct path `:305`)
- **Issue:** The `AliasPlan::Through` path records raw `ResourceBarrier`/`CopyTextureRegion` on `from`/`to` without `list.flush_pending_barriers()`, so coalesced enhanced title barriers queued in `HostList.pending_barriers` are emitted after the copies.
- **Trigger:** A placed view aliases a host-backed texture in another format family (or `LARP_ALIAS_DIRECT=0`) with pending title barriers for source/destination.
- **Impact:** Copies read/write title textures before their queued transitions are recorded — corrupted texels or D3D12 validation/device removal.
- **Fix:** Call `list.flush_pending_barriers()` before the raw barrier/copy block at `texture.rs:375-390`, matching Direct.
- **Status:** Fixed, fixed in `fix/audit-bugs` (`vodka-audit` worktree, uncommitted): Through path flushes pending title barriers.
