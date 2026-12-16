#!/usr/bin/env bash
# Put a DLSSNR-AMD build beside vodka.exe for `neural_rendering = amd`
# (Radeon RX 9000 under Proton). The source folder holds dlssnr_core.dll and
# dlssnr-amd/ (shaders plus the CC_*.bin weights made from your own
# nvngx_dlssnr.dll by DLSSNR-AMD's model-tools/extract_model.sh).
#
#   linux/install-dlss-nr-amd.sh <folder with vodka.exe> <built dlss-nr-amd folder>
#
# VODKA checks the same hashes again at run time and refuses anything else.
set -euo pipefail
vodka=${1:?usage: install-dlss-nr-amd.sh <vodka folder> <dlss-nr-amd folder>}
src=${2:?usage: install-dlss-nr-amd.sh <vodka folder> <dlss-nr-amd folder>}
[[ -f "$vodka/vodka.exe" ]] || { echo "no vodka.exe in $vodka" >&2; exit 1; }

check() {  # <file> <sha256>
    echo "$2  $1" | sha256sum -c --quiet - || { echo "unexpected file: $1" >&2; exit 1; }
}
# Keep in sync with CORES and MODELS in crates/larp-gpu/src/dlss/nr/runtime/amd.rs.
check "$src/dlssnr_core.dll" 041df668980df142c1b20bfcbca6367850f9dc29b3ae6dab9c338a0a73d80f24
check "$src/dlssnr-amd/CC_SMALL_FP8.bin" 7e966e2639dbec6596aa0bac3b8761137d2c40ca8cb4aca30df7ca10043c6e33
if [[ -f "$src/dlssnr-amd/CC_SILVER_AARDWOLD.bin" ]]; then
    check "$src/dlssnr-amd/CC_SILVER_AARDWOLD.bin" 2b41c888cf4155b8958c665ba64018ab0bd25c85fc71a2b6db86d0d04d1f7fbd
fi
[[ -f "$src/dlssnr-amd/shaders/shader-constants.txt" ]] || { echo "no shaders in $src/dlssnr-amd" >&2; exit 1; }

dst="$vodka/dlss-nr-amd"
[[ -L "$dst" ]] && { echo "$dst is a link; VODKA refuses linked folders" >&2; exit 1; }
mkdir -p -- "$dst"
# Plain copies: VODKA rejects reparse points (symlinks) anywhere on the path.
cp -r --no-dereference -- "$src/." "$dst/"
echo "installed into $dst"
echo "set neural_rendering = amd (launcher: Neural Rendering -> AMD), choose FSR or XeSS, run under GE-Proton or Proton Experimental"
