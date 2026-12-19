# Register pressure of translated shaders

The console runs the title's heaviest compute programs with modest register counts. Translated and
compiled again by a PC driver, the same programs can land on the 256-VGPR ceiling and spill to scratch
memory. Fewer waves fit per SIMD and every spill is a memory round trip. This page explains how to
measure that without the game running, what causes it in translated code, what the translator does
about it, and how to repeat the work on another GPU family.

Measured on an RX 6800 (RDNA 2, gfx1030) with the installed Adrenalin compiler. Other families are
expected rather than measured; see [Other GPUs](#other-gpus).

## Measure offline with the real driver

Radeon GPU Analyzer's DX12 back end (`utils/dx12/dx12_backend.exe`) compiles a DXIL blob through the
installed driver, not a model of it, so the register counts are the ones the game gets.

1. `LARP_TRANSLATE_PROFILE=<family> LARP_EMIT_DUMP=<dir> vodka.exe translate --list <shaders>` writes
   every translated program as the layer would make it for that GPU family (`nvidia`, `amd`,
   `amd-rdna2`, `amd-rdna4`, `amd-wine`).
2. Compute programs: `dx12_backend --comp-dxbc <dxil> --rs-bin rs.bin -b out.elf`, then
   `llvm-readobj --notes out.elf` gives `.vgpr_count`, `.sgpr_count` and `.scratch_memory_size`
   (`llvm-objdump -d --mcpu=gfx1030` shows the ISA). `rs.bin` is a wide root signature
   (`scripts/shader-census/rootsig.hlsl`: every space as unbounded tables) that fits any translated
   program.
3. Pixel programs need a pipeline. `scripts/shader-census/psgen.py` reads the pixel program's input
   signature and writes a pass-through vertex program whose outputs sit in exactly the registers and
   components the pixel stage reads, plus a pipeline state for `dx12_backend --vert-dxbc --pixel-dxbc --pso`.

`scripts/shader-census/census_cs.sh` and `census_ps.sh` do this for the whole title in parallel
(about 15 minutes for 2,682 compute programs on 36 threads). Notes:

- RGA's driverless offline mode has no gfx1030 target, and `dx12_backend -c <asic>` is ignored for
  DX12: it always compiles for the installed card. Measure each family on that family's hardware.
- Some settings make the driver compiler grow without bound on one program (150 GB+ commit seen).
  The census kills any single compile above `MEMCAP_GB` (default 16).
- Rank by what the program costs in game (`LARP_CARD_TIMES`, "the card's time by what ran"), not by
  register count alone. Seven programs still spill here, all 1024-thread groups (the group must fit
  one CU, so 64 VGPRs at most; the console uses 32-63), and none of them shows up in the frame cost.

## Why translated code needs more registers

Found by reading the driver's ISA and live-register report (`rga --livereg`) at the peak of each heavy
program and tracing the live values back to the translator's IR:

1. **Joins inside loops.** Console code jumps freely. A block reached from several places inside a loop
   becomes, after the driver's control-flow structurizer, a per-lane path-id state machine with extra
   loop-carried values, and everything live on any path stays live across the whole loop.
2. **Loop-limit exits through one shared block.** Every console loop is capped (`LOOP_LIMIT`). When the
   cap ends the invocation through one shared return block, those edges make the structurizer wrap
   whole loop bodies in divergent regions.
3. **Empty edge blocks.** Each forward edge into a join gets a block of its own, most of them empty. A
   loop whose exits lead to one join then has one empty exit block per exit, joined again behind
   per-lane flags.
4. **Hoisting and common subexpressions.** Cross-block CSE and hoisting lengthen live ranges, and heap
   descriptors (8 SGPRs per texture) kept alive push the SGPR file to its limit (102 of ~104 in the worst
   program). Uniform values then overflow into VGPRs. Making more values uniform is worse: one program
   went from 192 to 2,832 bytes of spill.
5. **Old values of guarded writes.** A write under a lane guard becomes `select(guard, new, old)`, so
   the old value stays live up to it, even where the console's compiler had reused the register for
   an unrelated, dead variable. In the irradiance-cache pass this alone held it at 256 VGPRs.
6. **Strict float emulation.** Exact console min/max and legacy-multiply rules cost about 29 % of the
   instructions in the 65 heaviest programs.

## What the translator does

| switch | default | what | source |
|---|---|---|---|
| `LARP_JOIN_EDGES` | native AMD (unchanged) | leave empty edge blocks out | cool_fox (upstream larp), Aintor vodka-rdna #164 |
| `LARP_LOOP_TAILS` | RDNA 2 (new) | copy a join reached from several places inside a loop into each predecessor; growth capped at +25 %, all or nothing | Aintor, vodka-rdna #196 |
| `LARP_LOOP_EXIT` | RDNA 2 (new) | a loop that reaches its limit leaves through its own exit, not the shared return | Aintor, vodka-rdna #159 |
| per-program profiles | RDNA 2 table (new) | CSE / sink / rematerialization variant per program, picked by census | profiles from nerofrizzy's Whiskey; RDNA 2 picks measured here |
| `LARP_DEAD_OLD` | RDNA 2, four programs (new) | drop the old value of a guarded write whose kept lanes nothing reads | new here |
| `LARP_CSE_LOCAL` | `bools` on RDNA 2 (new) | keep i1 `and`/`or`/`xor` block-local instead of sharing them across blocks (the AMD driver miscompiles the cross-block form of `5a51983c7d66607b`; the two forms are equivalent SSA) | new here |
| `LARP_AMD_FAST_FP` | on for RDNA 2 (new) | fast float math, as NVIDIA and RDNA 4 already have | VGLALALA vodka-rdna #76 (RDNA 4) |

`=0` turns each one off and `=1` turns it on for any GPU (for `LARP_CSE_LOCAL`, `0`/`off`/`none`
turns the `bools` default off). `LARP_SHADER_PROFILES` still wins over the
RDNA 2 table. Every switch is part of the shader cache key.

Semantics: join edges and loop tails move no instruction across a lane boundary. The loop exit only
differs after a loop has run into `LOOP_LIMIT`, which a normal frame does not reach. Profiles are
DXIL-level CSE, sinking and rematerialization choices. Fast math changes rounding.

### Why fast math was off on Radeon

vodka-rdna 91aa79c turned it off on RX 6000/7000 because black patches in indirect light were
suspected to be NaN/Inf from fast math. The linked reports never compared fast math on and off, one of
them turned out to be a missing shadow pass, and the one clean comparison (an RX 9060 XT) showed the
opposite: turning it off caused the dark squares, and vodka-rdna #76 turned it back on for RDNA 4.
VGLALALA's #1157 proposes a NaN/Inf-safe subset (0x19) for RX 6000/7000, and Neutralepflaume's #3953
enables fast math for 54 programs measured one by one on an RX 6600. Both are narrower than the
family default here; either can replace it (`LARP_RDNA2_TUNING=0` restores the previous behaviour).

## Results on RDNA 2

Offline, whole title, compute programs:

| | programs spilling | total spill | at 256 VGPR |
|---|---|---|---|
| before | 52 | 87,712 B | 65 |
| loop tails + loop exit | 9 | 2,432 B | 2 |
| + join edges | 8 | 1,392 B | 1 |

The 65 heaviest by step: 85.0 KB, then 61.7 KB with tails, 2.8 KB with the exit alone, 256 B with
both, and 192 B with join edges. Profiles: the sum of waves per SIMD over the 65 heaviest goes from
427 to 482. Fast math with re-picked profiles gives 22 more programs a wave (the irradiance-cache shade
pass goes from 170 to 162 VGPRs, 5 to 6 waves). Pixel programs: none of 3,400 measured, including the
2,500 largest, spill.

In game, each profile entry was checked with a shadow test: the candidate translation and the current
one run on the same bound inputs and their output textures are compared byte for byte (39,681 SAME and
0 DIFFERENT over 20 programs with fast math; 24,078 and 7,599 SAME for the earlier lists). Every
program with any difference was left out of the table, and so was every program the test could not
compare (buffer-only outputs, or not dispatched at the test spot).

In game (measured on a v0.7.6-based build carrying the same changes as environment switches; the
v0.7.7 port on its defaults gives the same waves per SIMD over the 64 heaviest offline),
RX 6800 16 GB, Xeon (Haswell-EP, 18 cores), the same save at a heavy city spot at dusk,
camera still, warm cache (`shader_misses` 0-2), XeSS frame generation 2x, one executable with only
the environment changed, save restored before every run, last 150 s of 210 s steady. Frames are
rendered frames (presents), not generated ones. Runs in the order A B C, C B A A C B.

| | runs (fps median) | median | frame ms p50 / p95 / p99 | graphics queue ms per frame | idle between lists | GPU W / load |
|---|---|---|---|---|---|---|
| A: all of this off, strict math | 28.0, 28.6, 28.6 | 28.6 | 34.8 / 36.7 / 37.8 | 32.0 | 2.9 ms | 131 W / 97 % |
| B: shape fixes + profiles, strict math | 32.3, 32.8, 32.6 | 32.6 | 30.4 / 33.0 / 34.1 | 27.0 | 3.5 ms | 127 W / 96 % |
| C: B + fast math (this PR on RDNA 2) | 34.7, 34.6, 35.2 | 34.7 | 28.3 / 32.6 / 35.0 | 22.6 | 6.2 ms | 124 W / 94 % |

C against A: +21 % fps, -30 % graphics-queue time per frame, p95 frame time 36.7 -> 32.6 ms, no
frame over 50 ms in any scored window. Process commit (22.8-23.3 GB) and VRAM in use (10.8-11.0 GB)
do not change between A, B and C. In C the graphics queue idles 6.2 ms a frame between command lists
(1.4 ms of it with work not yet submitted): this spot is now limited by the CPU side of submission,
not by shader time, so the fps gain is smaller than the GPU-time gain.

## Repeat it on another GPU family

1. Build `vodka.exe` from this tree and install RGA 2.x. Run `census_cs.sh` with
   `PROFILE=<family>` and every new switch off (`LARP_LOOP_TAILS=0 LARP_LOOP_EXIT=0 LARP_JOIN_EDGES=0`),
   then with each switch on alone, then all of them. Keep the switch only if spill and waves improve.
2. For profiles, run the census once per profile on the heaviest programs (`OptProfile` names in
   `by_hash.rs`) and keep, per program, the one with the most waves (`min(16, 1024 / roundup(VGPR, 8))`
   for wave32 on RDNA 2; RDNA 3's register file is 50 % larger) and no more spill.
3. Check every pick in game with a byte comparison of outputs. A family table belongs beside
   `profiles_rdna2.rs`, gated on that family only.
4. Fast math: compare on and off visually (shaded areas, sun reflections on water and glass, thin
   objects against the sky). A byte comparison cannot judge it because rounding differs.
5. Measure in game at a fixed spot from a save, warm cache, nothing else running, and alternate the
   configurations ([performance](performance.md), [visual checks](../visual-regression.md)).

## Other GPUs

- **RDNA 2 (RX 6000).** Same register file and compiler target as the RX 6800 across the family, so
  the counts above apply.
- **RDNA 3 (RX 7000).** Loop tails and join edges come from vodka-rdna, which validated them there. The
  larger register file gives 256-VGPR programs more waves already, but spill at the 256 cap is the same
  problem. The loop exit, the profile table and fast math stay off until someone measures them there.
- **RDNA 4 (RX 9000).** Fast math is already on. The rest as RDNA 3, unmeasured.
- **NVIDIA.** Nothing here changes NVIDIA's translation: every new default is gated on AMD or RDNA 2.
  The control-flow fixes may help any structurizing compiler, but that is unmeasured.

## Not done yet

- **Submission gaps.** With shader time down, the graphics queue idles 3-6 ms a frame between command
  lists at the heavy test spot (load 93-97 %). The frame is now set by the submission side.
- **The ray-activation pass** still uses 256 VGPRs with 128 B of spill with everything on. The driver builds 15 compare
  chains on first-lane reads that our DXIL does not contain. Its `rematonly` profile compiles to 0 B
  scratch with current defaults (256 VGPR, 101 SGPR, DXIL 123,180 B vs auto 256 VGPR, 102 SGPR,
  128 B scratch, 129,984 B, RX 6800 RGA), but the shadow test cannot compare it (buffer outputs
  only); a dxsim compare hit its 100k-step cap on the first seed/group for both forms.
- **Unmeasured offline:** 334 ray-query compute programs (need a DXR-capable compile path) and about
  8,600 mid-size pixel programs.
- **Dead old values on more programs.** The analysis runs on any program (`LARP_DEAD_OLD=1`), and four
  are on by default on RDNA 2. Only the irradiance-cache shade pass (`a53a7977`) has had the in-game
  shadow test so far; an offline sweep of dead-old over the 64 heaviest compute programs (RX 6800,
  `LARP_CSE_LOCAL=bools` as in the V5 play build) found three further wins: `be14e72d`
  CS_IrradianceCache_ShadeSecondary 237 -> 200 VGPRs (4 -> 5 waves, DXIL 202,788 -> 192,240 B),
  `17af15c4` CS_Prop_BatchCull and `55679a05` CS_Tree_BatchCull 96 -> 80 VGPRs (10 -> 12 waves). All
  three were compared with dxsim (32/32, 32/32 and 29/29 same stores, fewer instructions) and still
  need the in-game shadow test. Each further program needs its own byte comparison; the first version
  was wrong in a way only the game showed (red tint).
- Pass-level choices per program: one program goes from 238 to 186 VGPRs without the guard pass,
  another from 192 to 144 B of spill without fixed-buffer load reuse. There is no per-program pass
  mask yet. Offline single-pass and pair-off sweeps over the 8 remaining compute spillers in the V5
  play config (`LARP_CSE_LOCAL=bools`) did not find a broad win: only `1d434307` lost its 16 B spill
  with `WIDE` off (DXIL +368 B), while `39f0e9ae` dropped 128 -> 32 B only with `DEAD` off
  (DXIL +40 KB); the 1024-thread-group spillers did not improve without larger DXIL growth.
