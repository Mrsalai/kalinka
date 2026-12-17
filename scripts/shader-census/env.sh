# Settings for the shader census scripts. Override any of these in the environment.
#   VODKA      vodka.exe built from this tree (cargo build --release -p larp)
#   GAME_DIR   the game folder (shaders.rpf inside)
#   RGA        Radeon GPU Analyzer 2.x folder (utils/dx12/dx12_backend.exe, utils/lc/opencl/bin/llvm-*.exe)
#   DXC        dxc.exe (Windows SDK or Vulkan SDK) for psgen.py and rs.bin
#   PROFILE    translation profile the DXIL is made for (nvidia, amd, amd-rdna2, amd-rdna4)
#   OUT        work folder
: "${VODKA:=target/release/vodka.exe}"
: "${GAME_DIR:?set GAME_DIR to the game folder}"
: "${RGA:?set RGA to the Radeon GPU Analyzer folder}"
: "${DXC:=dxc}"
: "${PROFILE:=amd-rdna2}"
: "${OUT:=shader-census-out}"
DX12_BACKEND="$RGA/utils/dx12/dx12_backend.exe"
READOBJ="$RGA/utils/lc/opencl/bin/llvm-readobj.exe"
OBJDUMP="$RGA/utils/lc/opencl/bin/llvm-objdump.exe"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
w() { cygpath -w "$1" 2>/dev/null || echo "$1"; }
# Wide root signature for any translated program: every space 0-7 as unbounded tables, heaps
# directly indexed. Built once.
rootsig() {
  [ -s "$OUT/rs.bin" ] || "$DXC" -T rootsig_1_1 -E RS "$(w "$HERE/rootsig.hlsl")" -Fo "$(w "$OUT/rs.bin")" >/dev/null
}
