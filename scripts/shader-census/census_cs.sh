#!/bin/bash
# census_cs.sh <tag> [hash16 ...]: translate (all programs, or the hashes given) as $PROFILE,
# compile every compute program with the installed Radeon driver (dx12_backend: RGA's DX12 path
# goes through the real driver compiler, so the numbers are what the game gets), and print
# "hash scratch=<bytes> vgpr=<n> sgpr=<n> dxil=<bytes>" per program into $OUT/<tag>.res.
# Extra translator switches pass through the environment (LARP_SHADER_PROFILES, LARP_SHADER_OPT,
# LARP_LOOP_TAILS, LARP_AMD_FAST_FP, ...). P = parallel compiles (default: logical cores).
# MEMCAP_GB: kill a single compile above this private size (default 16; some translator settings
# make the driver compiler grow past 150 GB).
. "$(dirname "$0")/env.sh"
tag=$1; shift
d="$OUT/$tag"; rm -rf "$d"; mkdir -p "$d/emit"; rootsig
export LARP_GAME_DIR="$(w "$GAME_DIR")" LARP_EMIT_DUMP="$(w "$d/emit")" LARP_TRANSLATE_PROFILE="$PROFILE"
[ $# -gt 0 ] && export LARP_TRANSLATE_ONLY=$(IFS=,; echo "$*")
"$VODKA" translate --list "$(w "$GAME_DIR/shaders.rpf")" > "$d/list.txt" 2>&1
( while [ ! -f "$d/.done" ]; do
    powershell -NoProfile -c "Get-Process dx12_backend -EA 0 | ? PrivateMemorySize64 -gt ${MEMCAP_GB:-16}GB | Stop-Process -Force" 2>/dev/null; sleep 4
  done ) &
one() { f=$1; d=$2
  h=$(echo "$f" | sed -E 's/.*__([0-9a-f]{16})__.*/\1/'); b="$d/$h.bin"
  "$DX12_BACKEND" --comp-dxbc "$(w "$d/emit/$f")" --rs-bin "$(w "$OUT/rs.bin")" -b "$(w "$b")" >/dev/null 2>&1
  n=$("$READOBJ" --notes "$b" 2>/dev/null)
  g() { echo "$n" | awk -v k="$1" '$1==k{print $2; exit}'; }
  [ -z "$(g .vgpr_count:)" ] && { echo "$h fail"; return; }
  echo "$h scratch=$(g .scratch_memory_size:) vgpr=$(g .vgpr_count:) sgpr=$(g .sgpr_count:) dxil=$(stat -c %s "$d/emit/$f")"; }
export -f one w; export DX12_BACKEND READOBJ OUT
ls "$d/emit" | grep "_Cs.dxil$" | xargs -P "${P:-$(nproc)}" -I{} bash -c 'one "$@"' _ {} "$d" > "$OUT/$tag.res"
touch "$d/.done"
awk '{split($2,a,"=");split($3,b,"="); if(a[2]>0){n++; s+=a[2]} if(b[2]==256)c++} END{printf "%s: %d programs, %d spill (%d bytes), %d at 256 VGPR\n", FILENAME, NR, n, s, c}' "$OUT/$tag.res"
