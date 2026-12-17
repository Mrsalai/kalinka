#!/bin/bash
# census_ps.sh <tag> [hash16 ...]: like census_cs.sh for pixel programs. A pixel program needs a
# whole graphics pipeline to compile, so psgen.py writes a pass-through vertex program matching
# its input signature and a pipeline state; the pixel stage's registers go to $OUT/<tag>.ps.csv
# (hash,scratch,vgpr,sgpr,file). Run census_cs.sh first with the same tag (it translates).
. "$(dirname "$0")/env.sh"
tag=$1; d="$OUT/$tag"; rootsig; mkdir -p "$d/psbin"
one() { f=$1; d=$2
  h=$(echo "$f" | sed -E 's/.*__([0-9a-f]{16})__.*/\1/'); wd="$d/psbin/$h"; b="$wd/p.bin"
  py -3 -I "$HERE/psgen.py" "$d/emit/$f" "$wd" 2>/dev/null || { echo "$h,gen,?,?,$f"; return; }
  "$DX12_BACKEND" --vert-dxbc "$(w "$wd/vs.dxil")" --pixel-dxbc "$(w "$d/emit/$f")" --rs-bin "$(w "$OUT/rs.bin")" \
    --pso "$(w "$wd/state.gpso")" -b "$(w "$b")" >/dev/null 2>&1
  "$READOBJ" --notes "$b" 2>/dev/null | awk -v h="$h" -v f="$f" '
    /^      \.[a-z]+:$/ {st=$1}
    st==".ps:" && $1==".vgpr_count:" {v=$2} st==".ps:" && $1==".sgpr_count:" {s=$2} st==".ps:" && $1==".scratch_memory_size:" {sc=$2}
    END { if (v=="") print h",fail,?,?,"f; else print h","(sc==""?0:sc)","v","s","f }'; }
export -f one w; export DX12_BACKEND READOBJ OUT HERE DXC
ls "$d/emit" | grep "_Ps.dxil$" | xargs -P "${P:-$(nproc)}" -I{} bash -c 'one "$@"' _ {} "$d" > "$OUT/$tag.ps.csv"
awk -F, '$2+0>0{n++; s+=$2} $3==256{c++} END{printf "%d pixel programs, %d spill (%d bytes), %d at 256 VGPR\n", NR, n, s, c}' "$OUT/$tag.ps.csv"
