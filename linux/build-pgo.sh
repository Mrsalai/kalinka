#!/usr/bin/env bash
# Profile-guided optimisation of vodka.exe, cross-built from Linux.
#
#   bash linux/build-pgo.sh gen    instrumented build (+ timed dump hook) -> target-pgo-gen/
#   bash linux/build-pgo.sh merge  raw profiles (pgo/raw/*) -> pgo/vodka.profdata
#   bash linux/build-pgo.sh use    optimised build from pgo/vodka.profdata -> target-pgo-use/
#
# Run the instrumented exe with LLVM_PROFILE_FILE and optionally
# LARP_PGO_RESET_AT_SECS / LARP_PGO_DUMP_AT_SECS (defaults 240 / 690), for
# example LLVM_PROFILE_FILE=C:\Vodka\vodka-pgo-%p.profraw, in a folder the
# game's Wine prefix can write. Copy the files into pgo/raw/ (or set PGO_PROFRAW).
# The profile is only valid for the commit it was collected on: after any source
# change, redo gen, collection, merge and use.
#
# Environment: PGO_PROFRAW (glob of raw profiles, default
# pgo/raw/*), PGO_PROFDATA (merged profile,
# default pgo/vodka.profdata), RUSTFLAGS_BASE (default -C target-cpu=x86-64-v3).
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
root=$PWD
target=x86_64-pc-windows-msvc
channel=$(sed -n 's/^channel = "\([^"]*\)".*/\1/p' rust-toolchain.toml)
export RUSTUP_AUTO_INSTALL=0 RUSTUP_TOOLCHAIN="$channel"
base=${RUSTFLAGS_BASE:--C target-cpu=x86-64-v3}
profdata=${PGO_PROFDATA:-$root/pgo/vodka.profdata}
commit=$(git rev-parse --short=12 HEAD)

usage() { echo 'Usage: bash linux/build-pgo.sh gen|merge|use' >&2; exit 2; }
[[ $# -eq 1 ]] || usage

case $1 in
    gen)
        export CARGO_TARGET_DIR=$root/target-pgo-gen
        export VODKA_BUILD_ID=${VODKA_BUILD_ID:-pgo-gen-$commit}
        # RUSTFLAGS with --target does not reach build scripts: only the Rust
        # code of the exe is instrumented. The path is a default only;
        # LLVM_PROFILE_FILE overrides it at run time.
        RUSTFLAGS="$base -Cprofile-generate=C:/Vodka/pgo-unused" \
            cargo xwin build --locked --release --target "$target" -p larp --features pgo-dump
        echo "Built $CARGO_TARGET_DIR/$target/release/vodka.exe ($VODKA_BUILD_ID)"
        ;;
    merge)
        pd=$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/llvm-profdata
        [[ -x $pd ]] || { echo "Missing $pd: rustup component add llvm-tools --toolchain $channel" >&2; exit 1; }
        shopt -s nullglob
        # shellcheck disable=SC2206
        raws=(${PGO_PROFRAW:-$root/pgo/raw/*})
        [[ ${#raws[@]} -gt 0 ]] || { echo 'No raw profiles found (set PGO_PROFRAW).' >&2; exit 1; }
        mkdir -p -- "$(dirname -- "$profdata")"
        "$pd" merge -o "$profdata" "${raws[@]}"
        "$pd" show "$profdata" | tail -n 4
        echo "Merged ${#raws[@]} profile(s) into $profdata"
        ;;
    use)
        [[ -f $profdata ]] || { echo "Missing $profdata: run merge first." >&2; exit 1; }
        export CARGO_TARGET_DIR=$root/target-pgo-use
        export VODKA_BUILD_ID=${VODKA_BUILD_ID:-pgo-$commit}
        RUSTFLAGS="$base -Cprofile-use=$profdata" \
            cargo xwin build --locked --release --target "$target" -p larp
        echo "Built $CARGO_TARGET_DIR/$target/release/vodka.exe ($VODKA_BUILD_ID)"
        ;;
    *) usage ;;
esac
