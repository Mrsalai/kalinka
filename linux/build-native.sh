#!/usr/bin/env bash
# Build the Linux Tauri launcher for the current checkout.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Use native x86-64 Linux.' >&2; exit 1; }
commit=$(git rev-parse HEAD)
id=${VODKA_BUILD_ID:-${commit:0:12}-$(date -u +%Y%m%d%H%M%S)}
[[ $id =~ ^${commit:0:12}-[0-9]{14}$ ]] || { echo 'Build ID does not match the checkout.' >&2; exit 1; }
export VODKA_BUILD_ID="$id" VODKA_SOURCE_COMMIT="$commit"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/launcher/src-tauri/target}"
pnpm --dir launcher install --frozen-lockfile
pnpm --dir launcher build
cargo build --release --locked --manifest-path launcher/src-tauri/Cargo.toml
native=$CARGO_TARGET_DIR/release/larp-launcher
[[ -f $native && ! -L $native && -x $native ]] || { echo 'Missing native executable.' >&2; exit 1; }
[[ $(git rev-parse HEAD) == "$commit" ]] || { echo 'The checkout commit changed during the build.' >&2; exit 1; }
hash=$(sha256sum < "$native")
printf 'BuildId=%s\nLinuxLauncher=%s\nLinuxLauncherSha256=%s\n' "$id" "$native" "${hash%% *}"
