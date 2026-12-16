#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

root=$PWD
version=$(sed -n 's/^version = "\([^"]*\)".*/\1/p' launcher/src-tauri/Cargo.toml | head -n1)
commit=$(git rev-parse HEAD)
build_id=${VODKA_BUILD_ID:-${commit:0:12}-$(date -u +%Y%m%d%H%M%S)}
export VODKA_BUILD_ID="$build_id" VODKA_SOURCE_COMMIT="$commit"
dist=$root/dist
portable=$dist/vodka-win64
archive=$dist/vodka-linux-x86_64.tar.gz

CARGO_TARGET_DIR="$root/target" bash linux/build.sh
native_output=$(bash linux/build-native.sh)
printf '%s\n' "$native_output"
build_id=$(sed -n 's/^BuildId=//p' <<<"$native_output")
native=$(sed -n 's/^LinuxLauncher=//p' <<<"$native_output")
native_sha256=$(sed -n 's/^LinuxLauncherSha256=//p' <<<"$native_output")

[[ -n $build_id && -n $native && -n $native_sha256 ]] || { echo 'Could not read native build details.' >&2; exit 1; }
[[ -x $native ]] || { echo "Missing native launcher: $native" >&2; exit 1; }

rm -rf -- "$portable"
mkdir -p "$portable/licenses" "$portable/linux"
cp -- "$root/target/x86_64-pc-windows-msvc/release/vodka.exe" "$portable/vodka.exe"
cp -- "$root/LICENSE" "$root/README.md" "$root/CHANGELOG.md" "$portable/"
cp -- "$root/crates/larp-gpu/d3d12ma/LICENSE.txt" "$portable/licenses/D3D12MA-LICENSE.txt"
cp -- "$root/crates/larp-gpu/d3d12ma/NOTICES.txt" "$portable/licenses/D3D12MA-NOTICES.txt"
cp -- "$root/crates/larp-ultrawide/CREDITS.txt" "$portable/licenses/VI-Ultrawide-CREDITS.txt"
cp -a -- "$root/linux/common.sh" "$root/linux/run.sh" "$root/linux/setup.sh" "$root/linux/README.md" "$portable/linux"
cp -a -- "$root/target/shader-replace" "$portable/shader-replace"

python3 -B linux/package.py "$portable" "$archive" \
    --native "$native" \
    --sha256 "$native_sha256" \
    --commit "$commit" \
    --version "$version" \
    --build-id "$build_id"

printf 'Bundle=%s\nBundleSha256=%s\n' "$archive" "$(sha256sum < "$archive" | cut -d' ' -f1)"
