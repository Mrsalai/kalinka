# NOTICE

VIctory Bogdy is a modified version of the following GPL-3.0 programs:

- VODKA v0.7.3 (commit 8ae22b02; ported by feature into V2.4, see below; base v0.7.1, commit 0585b40, merged
  into V2.3; earlier bases v0.7.0, commit ad61e45, and v0.6.3, commit b419376), by skuza and contributors -
  https://github.com/skuza-oss/vodka - GPL-3.0. v0.7.0 credits, among others, Altroo, kstaff123, rinsrevenge
  and huesss (see its CHANGELOG.md).
- vodka-rdna, by VGLALALA - https://github.com/VGLALALA/vodka-rdna - GPL-3.0 (Radeon RT/reflection fixes up to
  v1.2.3, included in VODKA v0.7.0).
- larp, by larpcity / gamingwithhomie and contributors (LarpCity) - https://github.com/larpcity/larp
  (source: git.larpcity.xyz) - GPL-3.0.
- larp-amd, by iceboerg00 - https://github.com/iceboerg00/larp-amd - GPL-3.0 (AMD shader-compiler guard fdfe2bd
  and AMD changes ported one by one).
- Further AMD and shadow work carried in the bases above: SousaTrashBin, frontier, ReVictory-RDNA3, shadow9owo,
  and recompdev/Tequila v0.2.0 (Xmarc: shadows and the pipeline retention fallback).

Comments in the source name the original projects only through this file: names of other projects in code
comments, logs and the interface were replaced with neutral wording.

Modified files: VIctory Bogdy changed these sources (identifiers renamed from larp/vodka to bogdy, AMD changes,
identity) starting 2026-12-12, rebased on VODKA v0.7.0 on 2026-12-13; the ported changes are listed below, file by file.

- Project ReVIve - GPL-3.0: frame generation pacing helpers (pacing from GPU completion, late-pacer skip of superseded
  generated pictures, shown-pictures meter), as adapted in vodka-rdna 1.2.1 (commits 9cbe23f, 4bc17a6, 7215234).
- iceboerg00/larp-amd - GPL-3.0: AMD FidelityFX frame generation swap chain path (`BOGDY_FSR_FG_PROXY`, crates/bogdy-gpu
  src/fsrfg_proxy.rs: swap chain wrap, generation and present callbacks, interface drawn over every shown picture,
  pause before presenting without inputs), from larp-amd 4.5 / PR #622 (2629ebfe, a4d98c24) via VIctory V2.1
  (cce936ad, b34e834a); default on RX 9000 from the idea and measurements of larpcity/larp PR #3624 (not its code).

V2.2 performance ports (GPL-3.0 / GPL-3.0-or-later, adapted and renamed):
- vodka-rdna PR #79 (Sting Zhang), from VictoryX-dev/Revive PR #106 and MrEikka/jaxe: direct fed heap auto-on with
  GPU upload heaps, task-graph join wake, short wait spin.
- larp PR #6455 (aptenstudio): in-play pipeline waits split into created from blob and compiled (re-implemented).
- larp-amd amd-4.7.3 (3b762b7): a pipeline hold in which nothing is made for minutes ends with a log line.
- vodka PRs #1398 and #1401 (JustLuckyRobotics): streaming budget re-checked under the pager lock, fewer atomics on
  full pager releases (cherry-picked).
- vodka-rdna PR #80 (Sting Zhang), from VictoryX-dev/Revive PR #107: adaptive DirectStorage staging and worker cap,
  longer spare upload arena retention (as opt-in switches).
- larp 336c190 (Xyzstk, #3392): repeated checksum/fetch dispatches coalesced for disjoint buffer writes.

V2.3 fork fixes (GPL-3.0, adapted and renamed):
- larp 98afe781 (#4123, volkra; found by garlique): whole mip chain per depth slab of thick 3D textures.
- skuza-oss/vodka PR #1578 commit 22272e8a (hodenbaer; #1099 ilovetoscam; larp b43e9f4e, mythical): secondary
  console LOD bias.
- larp 3f516a15 (#6026, #6271, aptenstudio, Duan, yahiake, mihalij): zeros for pooled textures the title discards.
- VGLALALA/vodka-rdna 9cd83d0 (v1.4.1-pre.1; VRAM part also vodka PR #1377): deferred in-place TLAS swap, global
  UAV barriers, streaming pressure and heap release past the system's VRAM budget.
- shelbykb2/larp-rx6800 1529774d32 (shadow9owo): 4095-candidate end for ray query loops in 20 replacement shaders.
- skuza-oss/vodka PR #2460 (hodenbaer; open, not merged when taken): both Wave32 halves of a Full local shadow tile
  decide together, in `shaders/replace-amd/07c93bfb77fecebb.compute.hlsl` behind `BOGDY_SHADOW_TILE_MERGE` (off).
- larp fad4e5d2 (#6555, vanya890, ows): streaming loads for unsent mip reads from upload memory.

V2.4 fork ports (GPL-3.0, adapted and renamed):
- VGLALALA/vodka-rdna 20b03d5 (v1.4.1-pre.2): FSR host resources found before the dispatch's transitions; the XeSS
  reactive mask (BOGDY_XESS_REACTIVE); crash diagnostic switches kept out of the warm manifest.
- MrEikka/jaxe 7f9a303 (v2026.12.13.1, GPL-3.0-or-later): "all remaining" mip, slice and plane ranges clamped;
  BOGDY_MESH_WAVE32; BOGDY_BARRIER_FENCE=precise (`analyze_barrier_uav_fences`, upstream #5513) in
  `crates/bogdy-shader/src/emit/lower.rs`.

V2.4 larp ports (LarpCity/larp, GPL-3.0, adapted and renamed):
- 5bbbfdb6 (#6659, RussianSanta12): yield, not park, on streaming-pool refusal streaks (BOGDY_REFUSAL_PARK=1: old).
- 0d8cd4ec (#3237, #3438, ExzoTikStyle): second chance for views without a resource that are asked for again.
- 35746f06 (#4871): negative ray TMin clamped in seven replacements of the AMD set.
- f93a07e9 (mynzjerko): legacy barriers hold the depth twins and owned textures they name.
- 29028088 (#6640) and 22e84b85 (#6448, yahiake): execution-only switches keep the warm manifest.

## Linux run scripts (V2.4, `linux/`)

- How the program runs under Proton (Wine paths, Proton choice, pressure-vessel paths, the Microsoft compiler
  download and its pinned SHA-256s, the log file) follows the `linux/` scripts and `LARP_LOG_FILE` of
  skuza-oss/vodka v0.7.3 (8ae22b02, GPL-3.0), which credit XiRIseven (#204), LarpCity and HadesX23 (#1103).
- Windows 11 reported to the program for AMD frame generation, and naming the GPU choice: from
  Mhyster/vodka-linux-amd (288b338, GPL-3.0) - https://github.com/Mhyster/vodka-linux-amd.

V2.4 ports from VODKA v0.7.2 and v0.7.3 (skuza-oss/vodka, GPL-3.0, adapted and renamed; pull request numbers are
upstream's):
- BCPack decoding through fast-bcpack 0.2.0 (#470, SergeAx). fast-bcpack is MIT OR Apache-2.0, a fork of
  bcpack-rs (MIT); its rANS tables come from microsoft/silicon-rans (MIT).
- DirectStorage burst workers and batched writes of the decoded store.
- List translator scheduling (#2091), subrender worker defaults, XMA audio buffer lifetime and atomic context
  updates (#416), release of emptied card heaps on a thread of its own, GPU detile scratch pool (#1310).
- Texture compaction on its worker thread and shared lock for the texture store (JamesCicada #1675, hodenbaer #1580).
- Keyboard input returned after closing the menu, and reachable actions with the automatic pad layout.
- Guard of the arena's use counter (borxR #1689).
- DLSS 5 neural rendering, NVIDIA-signed model only (bangforyourbuck-sudo #479, somacoder #272; earlier work by
  Git-Uzair and morphberry, HDR by Giuseppe Barchetta, resolution scaling by Jx275).

Intel Arc support, experimental (not tested on an Arc card by this project): LarpCity/larp 1.4 (GPL-3.0,
daa8e617, #6591), adapted and renamed, Intel hosts only. Its authors named in larp's history: MaxiMaster3557
(cnf-bogdy-arc-b580: command memory, mesh rest, empty top level, exposure flush, committed-hit guard), Zum0DePapaya
(no-op blend of masked targets, #3990), emil-011 (exposure wait pair, #1156), and Arc VI's bogdy-on-arc for the
Alchemist measurements. Taken: Intel adapter detection, killed lanes leaving at the kill, no runtime background
shader work, pipeline workers by memory, retired pipelines, no-op blend, exposure waits, empty top level made whole,
one allocator a list, barycentric emulation (bary_gs.rs), ray-query committed-hit guard, LDS wave fence.

## Ported code

Source comments that say "Ported code: see NOTICE.md" refer to this table. Origins are given as the source
comments recorded them when the code was taken. Where the source comment did not state a licence (DILIH,
OceanDrive, DarlingLucia, longroad, VIctory-RTX, VIctory-Belobug-AMD, foxhound), the origin is a fork of the
GPL-3.0 base programs and is listed as GPL-3.0 on that basis. This program is GPL-3.0 as a whole. "upstream" means the base programs listed at the
top of this file.

| Our file(s) | Origin | Author(s) | Licence | Version / commit |
|---|---|---|---|---|
| crates/bogdy-game/src/hooks.rs (`AimVignette`), apps/bogdy/src/hooks.rs (`aim_vignette`) | Darner `crates/darner-loader/src/vi_patch.rs` (git.gtahub.st/trustno1/Darner); effect from ZiZc3's VI-Patch for the PS5 build (github.com/ZiZc3/VI-Patch), by way of VIda | TrustNo1; ZiZc3 | GPL-3.0 | release v2026.12.04.01 |
| crates/bogdy-shader/src/emit/postfx.rs, crates/bogdy-gpu/src/shader_cache.rs (screen effects left out), crates/bogdy-shader/src/emit/mod.rs (`translate_plain` order) | Darner `crates/darner-shader/src/emit/postfx.rs`, `darner-gpu` `shader_cache`; Darner took it from VIda (`victory-shader` `emit`), the vignette from a VIctory-MTrv0-Ultra build (2026-11-29), the gradient after ZiZc3's VI-Patch "No Dark Edges" | TrustNo1; ZiZc3 | GPL-3.0 / GPL-3.0-or-later | release v2026.12.04.01 |
| crates/bogdy-game/src/prompts/font.rs | Darner (tyr0nsur/Darner) `crates/darner-game/src/prompts/font.rs` | tyr0nsur / TrustNo1 | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-loader/src/callhook.rs | Darner `darner-loader` `callhook.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/mouselook.rs, crates/bogdy-hle/src/native_actions.rs (map/menu mouse) | Darner `mousehook.rs` (mouse aiming, map and fwui hooks, defaults) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/menumouse.rs | Darner `gameinput.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-hle/src/modules/gameinput/mnk.rs | Darner `mnk.rs` | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-gpu/src/hdr.rs | Darner / bandaid `hdr.rs` | TrustNo1; bandaid | GPL-3.0-or-later | v2026.12.04.01 |
| crates/bogdy-gpu/src/dlssfg.rs (vector scale, DLSS-G status and stuck switch-off) | Darner | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-gpu/src/watch.rs (`BOGDY_GUARD_HOT`) | Darner fork (`DARNER_GUARD_HOT`) | TrustNo1 | GPL-3.0 | commit de5c6f678 |
| crates/bogdy-shader/src/ir.rs (water mosaic fix) | Darner (`water_shading:CS_TransmissionVolumetrics_Tiled`) | TrustNo1 | GPL-3.0 | v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (`BOGDY_BVH_FENCES`, builder atomic ordering) | VIctory-Belobug-AMD; Darner `builder_fences` | their authors; TrustNo1 | GPL-3.0 | 72e748ea; v2026.12.04.01 |
| crates/bogdy-shader/src/emit/lower.rs (NVIDIA host float forms, native med3 clamp) | longroad; VIctory-RTX; foxhound; Darner | their authors | GPL-3.0 | longroad 630bdb4, VIctory-RTX 7ef45ba4 |
| crates/bogdy-game/src/hooks.rs, apps/bogdy/src/hooks.rs (camera turn limit, `BOGDY_TURN_LIMIT`) | SAS CNF BOGDY LAUNCHER 1.4.2, via upstream #3362 | SASKOMANDO | GPL-3.0 | 3c3ed03 |
| apps/bogdy/src/weather.rs, crates/bogdy-game/src/hooks.rs (`Weather`) | sov87/bogdy-weather-fix (https://github.com/sov87/bogdy-weather-fix; its patch targets `bogdy-dilih` `rel/1.2.2`) and upstream PR #3715 | sov87; maxdoorman | GPL-3.0-or-later | 4a675df |
| apps/bogdy/src/hooks.rs (slot changes / free-node test, #344) | upstream #709, based on lobomfz/VIctory-xmem#466; upstream ports by Kal0s-design and rinsrevenge | deebsy; vMohammad24 | GPL-3.0-or-later | upstream #709 |
| crates/bogdy-hle/src/modules/gameinput/haptics.rs | lobomfz/VIctory-xmem#273 `crates/victory-loader/src/haptics.rs` | lobomfz and contributors | GPL-3.0 | f9b5585 |
| crates/bogdy-hle/src/modules/gameinput/ps5_trigger.rs, crates/bogdy-hle/src/modules/gameinput/playstation.rs (light bar effects) | lobomfz/VIctory-xmem#273 `pad_effects.rs`, `dualsense.rs` | lobomfz and contributors | GPL-3.0 | #273 |
| crates/bogdy-hle/src/modules/gameinput/playstation.rs (DualShock 4 reading, rumble reports, CRC, tests) | FrancescoGelosoEterea/VIscosity `gameinput/hid.rs` | marquezini | GPL-3.0 | d8db7a0 |
| crates/bogdy-hle/src/speeddrop.rs (idea and offsets; own implementation) | Jarvis-69 21x9-custom fork `crates/*-hle/src/speedtex.rs` | Jarvis-69 | GPL-3.0 | 27fc426d |
| apps/bogdy/src/main.rs (mimalloc tuning), crates/bogdy-gpu/src/pipeline.rs (`BOGDY_SHED_DXIL`) | DarlingLucia (on the MiniXS v2.1 base; v2.1.1 low-spec preset) | DarlingLucia | GPL-3.0 | 03ad2d8 |
| crates/bogdy-gpu/src/cullfirst.rs (`DILIH_CULL_FIRST`, `cullwatch`), crates/bogdy-gpu/src/texevents.rs (`DILIH_FILLED_LEVELS`, `DILIH_FILLED_WATCH`) | DILIH | DILIH authors | GPL-3.0 | - |
| crates/bogdy-gpu/src/barriers.rs (same-sync merge, subsumption pass, test), crates/bogdy-gpu/src/host.rs (early copy drain), crates/bogdy-shader/src/emit/bitcode/opt.rs (`fold_simple_diamonds`) | OceanDrive (`victory-gpu` `barriers.rs`) | OceanDrive authors | GPL-3.0 | 58d4718b8b; 73a5cfdb78 |
| crates/bogdy-gpu/src/xefg.rs | MrEikka/jaxe `crates/jaxe-gpu/src/xefg.rs` | MrEikka | GPL-3.0 | - |
| crates/bogdy-gpu/src/antilag.rs (`BOGDY_ANTILAG_WITH_FG`, from its CHANGELOG findings) | LovelyCrybaby/thanos fork | LovelyCrybaby | GPL-3.0 | v5.6.0-rc3 |
| crates/bogdy-gpu/src/framewarp.rs (median-window axis calibrator) | chasmlol/reflex2-framewarp-reshade | chasmlol | as published by that project | - |
| crates/bogdy-gpu/src/dlssfg.rs (`BOGDY_FG_EVEN_START`) | larp-amd PR #1103 | iceboerg00 and contributors | GPL-3.0 | PR #1103 |
| crates/bogdy-gpu/src/host.rs (`BOGDY_SWAPCHAIN_WINDOW`, idea only; via our V2.1 170e6e18) | larp-amd PR #218 | iceboerg00 | GPL-3.0 | PR #218 |
| crates/bogdy-gpu/src/pipeline/compiler_guard.rs, crates/bogdy-gpu/d3d12ma/seh_guard.c | larp-amd AMD compiler guard, via upstream bbd26617 (v1.2.3) | iceboerg00 | GPL-3.0 | fdfe2bd |
| crates/bogdy-gpu/src/host.rs (scheduling and hitch counters), crates/bogdy-shader/src/emit/by_hash/whole.rs (megafist-dragon rule, BOGDY #468) | recompdev fork | recompdev; megafist-dragon | GPL-3.0 | v0.1.0; 94e3ef88 |
| crates/bogdy-gpu/src/pipeline/manifest.rs | larp `pipeline/manifest.rs` (gamingwithhomie69) | gamingwithhomie and contributors | GPL-3.0-or-later | - |
| crates/bogdy-gpu/src/submitahead.rs, crates/bogdy-gpu/src/queue.rs (`Ahead`) | upstream PR #5706 | upstream contributors | GPL-3.0-or-later | PR #5706 |
| crates/bogdy-hle/src/modules/gameinput/taps.rs | upstream | upstream contributors | GPL-3.0-or-later | a5be5808 |
| apps/bogdy/src/mods.rs | upstream `apps/*/src/mods.rs` (the `mods\` loader only) | upstream contributors | GPL-3.0 | - |
| crates/bogdy-ultrawide/ | VI-Ultrawide (https://github.com/outcome/VI-Ultrawide), see crates/bogdy-ultrawide/CREDITS.txt | outcome (LICENSE: PicaroDL) | MIT (crates/bogdy-ultrawide/LICENSE) | v0.1.11, b97f616 |

Short references such as "upstream #1234" or "upstream 94e3ef8" left in comments point to pull requests and
commits of the base programs above.

Contributions: framepace (pull requests #152-#158 to ByBogdy/victory-bogdy: comparison sampler fix and its tests,
input script world/repeat steps), kept with their authorship in the Git history.

The whole program is distributed under the GNU General Public License v3.0 (see LICENSE).
Copyright and license notices inside the source files are kept as received.
Bundled third-party libraries keep their own licenses: third-party/libdeflate-1.27 (MIT), third-party/opus-1.5.2 (BSD),
crates/bogdy-gpu/d3d12ma (D3D12 Memory Allocator, MIT).
The release package also ships, unchanged, files of Microsoft (DirectX Agility SDK), AMD (FidelityFX SDK / FSR),
Intel (XeSS SDK), SDL 3 and, when included, Bogdy Menu (MIT); their licences are in the package's licenses\ folder
and listed in licenses\THIRD-PARTY.txt. The Visual C++ runtime is not included (licenses\VCRedist-NOTICE.txt).

## Sources of ported code (moved here from source comments)

- `crates/bogdy-formats/src/bcpack.rs`: state. See @wish131400's single-block streams (larpcity/bogdy#1855) and
- `crates/bogdy-formats/src/bcpack.rs`: @SergeAx's fast-bcpack decoder (skuza-oss/vodka#470).
- `crates/bogdy-formats/src/bcpack/tests.rs`: (larpcity/bogdy#1855), via @SergeAx in skuza-oss/vodka#470, GPL-3.0-or-later.
- `crates/bogdy-formats/src/bcpack/tests.rs`: https://github.com/SergeAx/vodka/blob/f099b08011fc508d6c58969e36fb8616b28046ce/crates/bogdy-formats/src/bcpack.rs#L50-L62
- `crates/bogdy-formats/src/texture.rs`: Each thick slab repeats the whole chain (oVolkra, VODKA #991,
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#4123). Thin layouts have one depth slice per slab.
- `crates/bogdy-formats/src/texture.rs`: Multi-threaded row-band detile for large (>= 16 MiB) mips (`larpcity/bogdy#3635`).
- `crates/bogdy-formats/src/texture.rs`: larpcity/bogdy#3845. Per 16-slice slab, addrlib places one 64 KiB
- `crates/bogdy-formats/src/texture.rs`: Altroo's compiled addrlib case on larpcity/bogdy#4123. Coordinates
- `crates/bogdy-gpu/src/cardmem.rs`: (LarpCity PR #5691.)
- `crates/bogdy-gpu/src/cardmem.rs`: LarpCity PR #5691: the streaming pressure.
- `crates/bogdy-gpu/src/descriptor/host.rs`: VGLALALA/bogdy-rdna 1d86ea3. Keep the original flags and slot tracking:
- `crates/bogdy-gpu/src/dlss.rs`: Adapted from ZerefDragnee1l's LarpCity #1558. The title can leave the
- `crates/bogdy-gpu/src/dlss/bias_mask.rs`: Inspired by ZerefDragnee1l's LarpCity #1558. BOGDY normally supplies the
- `crates/bogdy-gpu/src/fillclose.rs`: Adapted from SnakeD's larpcity/bogdy #5409 (07309a08, GPL-3.0-or-later).
- `crates/bogdy-gpu/src/heaps.rs`: Isolate the buffer part of iguessrob's LarpCity #4574, following Fr4nzz's
- `crates/bogdy-gpu/src/heaps.rs`: (LarpCity PR #5691: HEAP on a large card, SMALL_CARD_HEAP under 10 GiB.)
- `crates/bogdy-gpu/src/host.rs`: Only GPU work is joined (Xyzstk, larpcity/bogdy#3392). Each CardRange
- `crates/bogdy-gpu/src/host/card_compare_tests.rs`: The two declaration densities from Xyzstk's larpcity/bogdy#3392.
- `crates/bogdy-gpu/src/mips.rs`: does not stall on D3D12MA::CreateResource (larpcity #3092).
- `crates/bogdy-gpu/src/mips/maintenance.rs`: Adapted from MrHumanRebel's BOGDY #947 (LarpCity #5698, 660b25f9,
- `crates/bogdy-gpu/src/ownedslab.rs`: Owned-copy slab placement defaults on (VGLALALA, bogdy#1634).
- `crates/bogdy-gpu/src/pipeline/make.rs`: Reuse the completed key only for identical inputs (mlmarcus, LarpCity #2905).
- `crates/bogdy-gpu/src/pipeline/make.rs`: VGLALALA #1161, bogdy-rdna #27 and v1.3.0 (#41, #47). The breakable-glass
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: Ported from LarpCity (`gamingwithhomie69/larpcity` `pipeline/manifest.rs`,
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: switches. Per-identity storage adapted from wh0am-i
- `crates/bogdy-gpu/src/pipeline/manifest.rs`: (skuza-oss/vodka#1314).
- `crates/bogdy-gpu/src/poolheap.rs`: Issue #215 / larpcity #1816 (hasmangreg, ivorycrayon): two alias-pool members
- `crates/bogdy-gpu/src/resource/texture_at_cache.rs`: Bounded per-thread lookup adapted from Bud-Open (LarpCity #1279,
- `crates/bogdy-gpu/src/rt.rs`: Adapted from iceboerg00/bogdy-amd 5414ec2 via VGLALALA/bogdy-rdna 6b35050
- `crates/bogdy-gpu/src/rt.rs`: and VGLALALA's BOGDY #1160.
- `crates/bogdy-gpu/src/shader_replace.rs`: 939 (ly05010419, LarpCity #5603): only bypass the Blackwell workaround
- `crates/bogdy-gpu/src/shadow.rs`: Adapted from ExzoTikStyle's LarpCity #6291, based on ZerefDragnee1l's #3987.
- `crates/bogdy-gpu/src/shadow.rs`: card_dirty takes its lock-free O(1) fast path (LarpCity #5646).
- `crates/bogdy-hle/src/modules/apu.rs`: (LarpCity #3858). Otherwise another producer can send a packet before
- `crates/bogdy-hle/src/modules/dsp.rs`: in the ring for the entire response (LarpCity #5132).
- `crates/bogdy-hle/src/modules/dstorage.rs`: Reuse the lane's allocation across batches (larpcity/bogdy #1984).
- `crates/bogdy-hle/src/modules/dstorage.rs`: buffer to avoid kernel writes into guarded pages (larpcity/bogdy #339).
- `crates/bogdy-hle/src/modules/dstorage.rs`: Synthetic GDK vectors from @wish131400 (larpcity/bogdy#1855) via @SergeAx
- `crates/bogdy-hle/src/modules/dstorage.rs`: (skuza-oss/vodka#470, GPL-3.0-or-later). See bogdy-formats/src/bcpack/tests.rs.
- `crates/bogdy-hle/src/modules/dstorage/scratch.rs`: larpcity/bogdy #1544). Archive reads and decoded store hits use the same
- `crates/bogdy-hle/src/modules/xmem.rs`: low 4 GiB even on a machine with ample RAM (DriifterSelf, LarpCity #736).
- `crates/bogdy-hle/src/modules/xmem/placeholder_tests/wine_sentinel.rs`: Adapted from jfm1894, larpcity/bogdy #6330, 5cd31811882b24fa6d38fa0741f84838d44297f3.
- `crates/bogdy-shader/src/emit/bitcode/opt.rs`: Adapted from hodenbaer's ped_searches fixture in skuza-oss/vodka#1489
- `crates/bogdy-shader/src/emit/bitcode/opt.rs`: LeagueRaINi (bogdy-amd#1026) and VGLALALA (bogdy#1162).
- `crates/bogdy-shader/src/emit/bitcode/opt/amd_branches.rs`: VGLALALA/bogdy-rdna 6b35050 and 1d86ea3. Keep other programs and WARP
- `crates/bogdy-shader/src/emit/bitcode/opt/amd_branches.rs`: record search (LeagueRaINi, bogdy-amd#1026, VGLALALA, bogdy#1162).
- `crates/bogdy-shader/src/emit/buffer_tests.rs`: Synthetic Wave64 compute programs adapted from LarpCity #6131. These exercise
- `crates/bogdy-shader/src/emit/by_hash.rs`: VGLALALA/bogdy-rdna 6b35050 and iceboerg00/bogdy-amd 526e909. This loses
- `crates/bogdy-shader/src/emit/by_hash/code.rs`: geektechniquestudios (larpcity/bogdy #2998), via rinsrevenge (BOGDY #404).
- `crates/bogdy-shader/src/emit/lower.rs`: Masked wave64 port from LarpCity #5857 and #5459 via lucasreis1, bogdy-rdna #51.
- `crates/bogdy-shader/src/emit/lower.rs`: LarpCity #6131. When lanes leave a loop independently, the two halves can
- `crates/bogdy-shader/src/emit/mod.rs`: VGLALALA, bogdy-rdna #76. Keep v0.7.0's default pass mask on the
- `crates/bogdy-shader/src/emit/mod.rs`: Adapted from VGLALALA/bogdy-rdna 91aa79c. Fast math can spread NaN/Inf
- `crates/bogdy-shader/src/emit/mod.rs`: VGLALALA, bogdy-rdna #63 (v1.3.3, retained in v1.4.0). Keep this
- `crates/bogdy-shader/src/emit/mod.rs`: Adapted from LarpCity #6131 and #6509. Never use a known unsafe split form on a
- `crates/bogdy-shader/src/emit/partial_wave_tests.rs`: Adapted from lanjak's LarpCity #5459 tests via lucasreis1, bogdy-rdna #51.
- `crates/bogdy-ultrawide/CREDITS.txt`: VODKA's ultrawide support (launcher: Graphics > Ultrawide, or BOGDY_ULTRAWIDE=1)
- `shaders/replace/0aa7934094794dbf.compute.hlsl`: Adapted from iws322112, LarpCity #183 via lucasreis1, bogdy-rdna #51.
