#!/usr/bin/env bash
set -euo pipefail
# shellcheck source=linux/common.sh
source "$(dirname -- "${BASH_SOURCE[0]}")/common.sh"

mode=play
prepare_mode=
print_env=0
game=
game_dir=
while (($#)); do
    case $1 in
        --dry-run|--config|--prepare|--prepare-shaders|--translate)
            [[ $mode == play ]] || die 'Choose only one of --dry-run, --config or --prepare.'
            mode=${1#--}
            if [[ $mode == prepare ]]; then
                shift
                case ${1:-} in
                    full|balanced|fast) prepare_mode=$1 ;;
                    *) die '--prepare requires full, balanced or fast.' ;;
                esac
            fi ;;
        --print-env) print_env=1 ;;
        -h|--help)
            echo 'Usage: bash linux/run.sh [--print-env] [--dry-run] GAME_EXE_OR_DIR [-- vodka run options...]'
            echo '       bash linux/run.sh [--print-env] --prepare full|balanced|fast GAME_EXE_OR_DIR'
            echo '       bash linux/run.sh [--print-env] --config'
            echo '       bash linux/run.sh [--print-env] --prepare-shaders|--translate GAME_DIR [-- options...]'
            echo 'Preparation scans the game directory without starting gameplay.'
            echo 'Only --print-env skips Wine/Proton. --dry-run loads the title and stops after import binding.'
            exit 0 ;;
        --)
            [[ $mode != prepare ]] || die '--prepare takes no additional arguments.'
            shift; break ;;
        -*) die "Unknown option $1. Put vodka run options after --." ;;
        *) [[ -z $game ]] || die 'Pass one game path.'; game=$1 ;;
    esac
    shift
done

if [[ $mode == config ]]; then
    [[ -z $game && $# == 0 ]] || die '--config takes no game path or additional arguments.'
    args=(config)
else
    game=${game:-${LARP_GAME_EXE:-}}
    [[ -n $game ]] || die 'Pass the game executable or folder, or set LARP_GAME_EXE.'
    [[ $game != *$'\r'* && $game != *$'\n'* ]] || die 'Invalid game path.'
    if [[ $mode == prepare-shaders || $mode == translate ]]; then
        [[ $game == /* ]] || die 'Use an absolute Linux path for the game.'
    fi
    if [[ -d $game ]]; then
        [[ -f $game/game_scarlett_master.exe ]] || game=$game/game
        game=$game/game_scarlett_master.exe
    fi
    [[ -f $game && -r $game ]] || die "Game executable missing or unreadable: $game"
    [[ ${game,,} == *.exe ]] || die 'Choose the game executable (.exe) or its folder.'
    game=$(linux_path "$game")
    game_dir=$(dirname -- "$game")
    export LARP_GAME_DIR
    LARP_GAME_DIR=$(wine_path "$game_dir")
    if [[ $mode == prepare-shaders || $mode == translate ]]; then
        args=("$mode" "$LARP_GAME_DIR" "$@")
    elif [[ $mode == prepare ]]; then
        # Scan the same directory the Windows launcher uses, including archives
        # alongside the executable, even when passed a parent or the file itself.
        args=(prepare-shaders "$(wine_path "$game_dir")" --prepare-mode "$prepare_mode")
    else
        # Only the wrapper controls execution. The second separator belongs to
        # clap and everything beyond it is a literal argument for the title.
        for arg in "$@"; do
            [[ $arg != -- ]] || break
            [[ $arg != --execute && $arg != --execute=* ]] || die 'Do not forward --execute. Omit --dry-run to play.'
        done
        args=(run "$(wine_path "$game")")
        if [[ $mode == play ]]; then args+=(--execute); fi
        args+=("$@")
    fi
fi

preflight
export LARP_DATA_DIR LARP_CACHE_DIR LARP_SHADER_REPLACE
LARP_DATA_DIR=$(wine_path "$data")
LARP_CACHE_DIR=$(wine_path "$cache")
LARP_SHADER_REPLACE=$(wine_path "$shaders")
# Some Proton builds lose the Windows process's stderr. An explicitly
# empty override disables the extra log, including under Proton.
if [[ $runner == proton ]]; then
    export LARP_LOG_FILE=${LARP_LOG_FILE-"$cache/last-run.log"}
fi
# Check before linux_path resolves links. A redirected log must not
# truncate an unrelated file or block launch on a pipe.
if [[ ${LARP_LOG_FILE:-} == /* && ( -L $LARP_LOG_FILE || ( -e $LARP_LOG_FILE && ! -f $LARP_LOG_FILE ) ) ]]; then
    printf 'Skipping non-regular VODKA log: %s\n' "$LARP_LOG_FILE" >&2
    export LARP_LOG_FILE=
fi
if ((!print_env)) && [[ -n ${LARP_LOG_FILE:-} ]]; then
    printf 'VODKA log: %s\n' "$LARP_LOG_FILE" >&2
fi
# The Linux path of the log, before it is translated for the CLI below.
guard_log=
if [[ ${LARP_LOG_FILE:-} == /* ]]; then guard_log=$LARP_LOG_FILE; fi
# Match the desktop launcher's FSR search order for direct and legacy launches.
# An explicit override (including an empty value) always wins.
if [[ ! -v LARP_FSR_PATH ]]; then
    fsr_loader=amd_fidelityfx_loader_dx12.dll
    if [[ -f $bin/fsr/$fsr_loader ]]; then
        export LARP_FSR_PATH="$bin/fsr"
    elif [[ -n $game_dir && -f $game_dir/bin/fsr/$fsr_loader ]]; then
        export LARP_FSR_PATH="$game_dir/bin/fsr"
    fi
fi
# Explicit optional runtime folders, bindings and logs use Windows paths
# inside the CLI. Keep already translated Windows overrides intact.
extra_paths=()
for key in LARP_FSR_PATH LARP_DLSS_PATH LARP_DLSS_INT8_DIR LARP_STREAMLINE_DIR LARP_XESS_PATH LARP_SDL_PATH LARP_MODS_DIR LARP_MNK_BINDINGS LARP_MFG_UNLOCKER LARP_LOG_FILE; do
    value=${!key:-}
    [[ -n $value ]] || continue
    [[ $value != *$'\n'* && $value != *$'\r'* ]] || die "Invalid path for $key"
    case $value in
        [a-zA-Z]:[\\/]*|\\\\*) continue ;;
        /*) ;;
        *) die "Use an absolute Linux or Windows path for $key." ;;
    esac
    path=$(linux_path "$value")
    if [[ $key == LARP_MNK_BINDINGS || $key == LARP_MFG_UNLOCKER || $key == LARP_LOG_FILE ]]; then
        extra_paths+=("$(dirname -- "$path")")
    else
        extra_paths+=("$path")
    fi
    mapped=$(wine_path "$path")
    export "$key=$mapped"
done
export VKD3D_CONFIG=${VKD3D_CONFIG-pipeline_library_app_cache}
if [[ $runner == proton ]]; then
    export STEAM_COMPAT_INSTALL_PATH=${STEAM_COMPAT_INSTALL_PATH:-$bin}
    expose_paths "$bin" "$shaders" "$data" "$cache" "$WINEPREFIX" "${extra_paths[@]}"
    if [[ -n $game_dir ]]; then expose_paths "$game_dir"; fi
else
    export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:+$WINEDLLOVERRIDES;}d3d12,d3d12core,dxgi=n"
fi
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:+$WINEDLLOVERRIDES;}d3dcompiler_47=n"
# Pass a Windows path to avoid GE-Proton routing the CLI via a GUI shim
# which loses stdout and the process exit status.
cmd=("$command_path" "$(wine_path "$bin/vodka.exe")" "${args[@]}")
if ((print_env)); then
    printf 'Runner=%s\nWINEPREFIX=%s\nLARP_DATA_DIR=%s\nLARP_CACHE_DIR=%s\nLARP_SHADER_REPLACE=%s\n' \
        "$runner" "$WINEPREFIX" "$LARP_DATA_DIR" "$LARP_CACHE_DIR" "$LARP_SHADER_REPLACE"
    if [[ $runner == proton ]]; then printf 'PROTONPATH=%s\n' "$PROTONPATH"; fi
    if [[ -n ${LARP_LOG_FILE:-} ]]; then printf 'LARP_LOG_FILE=%s\n' "$LARP_LOG_FILE"; fi
    if [[ -n ${LARP_FSR_PATH:-} ]]; then printf 'LARP_FSR_PATH=%s\n' "$LARP_FSR_PATH"; fi
    printf '%q ' "${cmd[@]}"
    printf '\n'
    exit 0
fi
mkdir -p -- "$data" "$cache" "$WINEPREFIX"

# Opt-in NVIDIA shader cache guard (LARP_GL_CACHE_GUARD=1, #3842). The driver
# keeps a consistent cache only when the process ends cleanly; after a crash
# the next launch recompiles far more than the crashed run's own pipelines.
# Snapshot the cache after each clean run and restore it after an unclean one.
# A play run is clean when it exits 0 and its log says the title ended with
# ExitProcess (#3844); a prepare run when it exits 0.
gl_guard=0
if [[ ${LARP_GL_CACHE_GUARD:-0} == 1 && ( $mode == play || $mode == prepare ) ]]; then
    gl_cache=${__GL_SHADER_DISK_CACHE_PATH:-}
    if [[ $gl_cache != /* || ! -d $gl_cache ]]; then
        printf 'VODKA: LARP_GL_CACHE_GUARD needs __GL_SHADER_DISK_CACHE_PATH set to an existing absolute directory; guard off.\n' >&2
    elif [[ $mode == play && -z $guard_log ]]; then
        printf 'VODKA: LARP_GL_CACHE_GUARD needs a VODKA log (LARP_LOG_FILE) to tell a clean exit; guard off.\n' >&2
    else
        gl_guard=1
        gl_cache=${gl_cache%/}
        gl_snapshot=$gl_cache.clean
        gl_state=$cache/gl-cache-guard.state
    fi
fi

# Replace $2 with a copy of $1 (reflinked where the filesystem allows).
gl_cache_copy() {
    rm -rf -- "$2.new"
    if cp -a --reflink=auto -- "$1" "$2.new"; then
        rm -rf -- "$2" && mv -- "$2.new" "$2"
    else
        rm -rf -- "$2.new"
        return 1
    fi
}

if ((gl_guard)); then
    # "running" left behind means the wrapper itself was killed.
    last=$(cat -- "$gl_state" 2>/dev/null || true)
    if [[ ( $last == running || $last == unclean ) && -f $gl_snapshot/.vodka-snapshot ]]; then
        if gl_cache_copy "$gl_snapshot" "$gl_cache"; then
            rm -f -- "$gl_cache/.vodka-snapshot"
            printf 'VODKA: the last run did not end cleanly; restored the NVIDIA shader cache snapshot.\n' >&2
        else
            printf 'VODKA: could not restore the NVIDIA shader cache snapshot; using the cache as it is.\n' >&2
        fi
    fi
    printf 'running\n' > "$gl_state"
    cd -- "$data"
    status=0
    "${cmd[@]}" || status=$?
    clean=0
    if ((status == 0)); then
        if [[ $mode == prepare ]] || grep -aq 'process ends with ExitProcess' -- "$guard_log" 2>/dev/null; then
            clean=1
        fi
    fi
    if ((clean)); then
        if gl_cache_copy "$gl_cache" "$gl_snapshot"; then
            : > "$gl_snapshot/.vodka-snapshot"
            printf 'clean\n' > "$gl_state"
        else
            printf 'VODKA: could not snapshot the NVIDIA shader cache.\n' >&2
            printf 'clean\n' > "$gl_state"
        fi
    else
        printf 'unclean\n' > "$gl_state"
    fi
    exit "$status"
fi
cd -- "$data"
exec "${cmd[@]}"
