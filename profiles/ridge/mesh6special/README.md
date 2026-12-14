# Ridge 6 single-header mesh specialization

This profile emits one meshlet per thread group for two audited Mesh programs. The host must select the matching code at bind time. Installing it globally in shader-replace would break the multi-header path.

| Suffix | Original MS bytecode | Existing binding |
| --- | --- | --- |
| cbvvis | cbv6/HASH.vis.dxil | promoted CBV with VIS6 |
| cbv | cbv6/HASH.dxil | promoted CBV |
| vis | geometry6c/HASH.dxil | compact with VIS6 |
| plain | extended/HASH.dxil for df4b, geometry5/HASH.dxil for a6a6 | compact |

## Binding contract

Use the exact original DXIL and stage interface. The old and new MS must share the same root signature, descriptor layout and compact-record offset. Preserve the final CBV promotion decision. Use the same PS and fixed pipeline state. A missing or mismatched variant, rejected pipeline, or unknown constants must select the matching generic program.

For these programs DWORD 17 of b0 is USER_ZERO. DWORD 13 is root slot 4, constant 0. Check the actual b0 data used for this draw before selecting the specialized PSO. A conservative predicate on the word slice is `len >= 18 && words[17] == 0 && (words[13] >> 29) == 0`. Use the generic program if indirect execution can override these words. A draw can change mode without changing either shader hash.

## Transformation

Both input programs construct the flattened lane ID from its low six bits plus bits 6–9. Their groups contain exactly 128 lanes. When the upper three mode bits are zero, all lanes use the same header and the vertex and primitive counts are 1 plus a 7-bit field. Both counts therefore fit 1–128. This removes the need to broadcast the counts per wave, clamp them again or convert local triangle indices to a second encoding.

The specialized program keeps the original title-buffer addressing and bounds checks. It calls SetMeshOutputCounts once after obtaining the header. Each live vertex writes its attributes before leaving its calculation branch. Two identical clip-distance stores reduce to one. Each live primitive then emits the original three local indices, or three zeros if any component exceeds the vertex range. Shader precision and the original VIS6 predicate are preserved.

## Checks

From the repository root with the usual Ridge DXIL tool and Windows SDK installed, run `node profiles/ridge/mesh6special/verify.cjs`. The generator rebuilds from SHA-256-pinned source DXIL, runs the validator and compares each disassembled instruction, output signature and resource list. Verification checks the eight tested binary digests, 2,097,152 combinations of lane and counts, and all 268,435,456 triangle triples and vertex limits. The generator only updates the checked-in binaries with `node profiles/ridge/mesh6special/generate.cjs --write`.

A separate RTX 5070 test compared each variant against its matching input on 96 synthetic batches of eight heterogeneous groups. All 768 comparisons matched the exported values and independent count and index checks. Actual in-game coverage, performance and image quality still require a matching gameplay capture.
