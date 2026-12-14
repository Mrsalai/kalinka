# Ridge 6 material branches

These seven private Mesh programs specialize conditions in the matching `../mesh6special/*.cbvvis.dxil` files. They require the same single-header guard, VIS6, constants, successful CBV6 binding, descriptor layout and PSO state as their inputs. A failure at any of those gates must select the corresponding unspecialized program. Never install these files globally in shader-replace.

| Shader | Material binding | Input tests in the base program | Available suffixes |
| --- | --- | --- | --- |
| df4b2c7798c14c90 | 10:0:r, tiny word 7, promoted CBV | +68 and +124 bytes | 0, 1, 2, 3, 124 |
| a6a6702e5c2a8ba9 | 10:0:r, tiny word 14, raw SRV | +124 bytes | 0, 2 |

For suffixes 0–3, bit zero gives `word68 != 0` and bit one gives `word124 != 0`. These are unsigned bit tests. In a6a6 bit zero is unused. The df4b suffix 124 folds only `word124 == 0` and leaves +68 dynamic.

The generator pins the input and output SHA256 values. Each condition occurs in two branches on a value read at a constant address. The transformation selects the known edge at each site, keeps the reachable instructions in order, and removes only dead predecessors from phi nodes. Each output is assembled and validated twice against the SDK, disassembled and checked for instruction equality.

## Runtime contract

Classify the resource used by the recorded draw. Reading mutable CPU memory when recording a command list cannot establish the value the GPU will see later. If the exact backing storage and read synchronization are unknown, use the generic single-header program.

A conservative GPU guard for a6a6.0 or df4b.124 is a D3D12 predicate on the eight bytes at relative offset 120 of the original material view. Require an aligned, in-bounds, predicate-readable source that cannot be modified by this command or concurrently. A zero value proves +124 is zero. Any other value selects the unspecialized path, including +120 nonzero with +124 zero. This single predicate does not prove both flags for df4b.0.

For identical one-operation mesh indirect calls with no root overrides, execute the specialized PSO with NOT_EQUAL_ZERO (skip on nonzero), then the matching unspecialized PSO with EQUAL_ZERO (skip on zero). Disable predication after the pair, restore the tracked PSO and avoid nesting with an existing predicate. The 64-bit condition must remain stable between the two tests.

## Reproduction

Build the SDK helper in ../tools/dxil.cpp. From the repository root run `node profiles/ridge/material6/generate.cjs` to validate and compare all files. The explicit `--write` flag regenerates the seven files only after all seven candidates have passed verification. Optional environment variables are DXC, DXIL_ASSEMBLER, DXIL_VALIDATOR and MATERIAL6_WORK.
