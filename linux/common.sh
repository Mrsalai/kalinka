#!/usr/bin/env bash
# Shared by run.sh and setup.sh. Adapted from XiRIseven's #204 and LarpCity.
# shellcheck shell=bash

die() { printf 'VODKA: %s\n' "$*" >&2; exit 1; }

linux_path() {
    local path
    [[ $1 != *$'\r'* && $1 != *$'\n'* ]] || die 'Wine paths cannot contain newlines.'
    # Check trailing newlines in symlink targets before command substitution.
    IFS= read -r -d '' path < <(realpath -mz -- "$1") || return 1
    [[ $path != *:* && $path != *\\* && $path != *$'\n'* && $path != *$'\r'* ]] ||
        die "Wine paths cannot contain colons, backslashes or newlines: $1"
    printf '%s\n' "$path"
}

wine_path() {
    printf 'Z:%s\n' "${1//\//\\}"
}

state_path() {
    local path parent
    [[ $1 == /* ]] || die "Use an absolute Linux path for $1"
    path=$(linux_path "$1") || return 1
    [[ $path != / ]] || die 'Use a dedicated directory, not /.'
    parent=$path
    while [[ -n $parent ]]; do
        [[ ! -f $parent/.larp-root ]] || die "Keep saves, prefix and caches outside the checkout: $path"
        parent=${parent%/*}
    done
    printf '%s\n' "$path"
}

layout() {
    local target candidate
    root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
    if [[ -f $root/vodka.exe ]]; then
        bin=$root
        shaders=$root/shader-replace
    else
        target=${CARGO_TARGET_DIR:-target}
        [[ $target == /* ]] || target=$root/$target
        bin=$target/x86_64-pc-windows-msvc/release
        shaders=$root/target/shader-replace
    fi
    bin=$(linux_path "$bin")
    if [[ -n ${LARP_SHADER_REPLACE:-} ]]; then
        [[ $LARP_SHADER_REPLACE == /* ]] || die 'Use an absolute Linux path for shader replacements.'
        shaders=$LARP_SHADER_REPLACE
    fi
    shaders=$(linux_path "$shaders")
    [[ -f $bin/vodka.exe && -r $bin/vodka.exe ]] ||
        die "Missing $bin/vodka.exe. Extract the complete portable ZIP or build with bash linux/build.sh."
    if [[ -n ${VODKA_EXPECTED_CORE:-} ]]; then
        [[ $bin/vodka.exe == "$VODKA_EXPECTED_CORE" && ! -L $bin/vodka.exe ]] ||
            die 'The selected runtime changed. Check the installation.'
    fi
    compiler=$bin/d3dcompiler_47.dll
    for candidate in "$bin"/[dD]3[dD][cC][oO][mM][pP][iI][lL][eE][rR]_47.[dD][lL][lL]; do
        [[ -e $candidate || -L $candidate ]] || continue
        [[ ! -e $compiler || $compiler -ef $candidate ]] ||
            die "Multiple copies of d3dcompiler_47.dll in $bin. Use a clean VODKA folder."
        compiler=$candidate
    done
    compiler_sha=3e56c1a0867aa04cbca948b3664fcac5d51275865cd044a45a3fd6ce636ee914
}

matches_hash() {
    local digest
    [[ -f $1 && -r $1 ]] || return 1
    digest=$(sha256sum < "$1") || return 1
    [[ ${digest%% *} == "$2" ]]
}

# HadesX23 (VODKA #1103) recommends GE-Proton 11-16 or newer. Proton discovery,
# secondary Steam library scanning, vkd3d-proton translator checks, and GPU
# environment helpers incorporate work from LarpCity (GPL-3.0).

detect_gpu_vendor() {
    local override=${LARP_LINUX_GPU:-auto}
    case ${override,,} in
        nvidia|amd|unknown) printf '%s\n' "${override,,}"; return 0 ;;
    esac
    local drm_dir=${LARP_DRM_SYSFS:-/sys/class/drm}
    local vendor_file vendor has_nvidia=0 has_amd=0
    for vendor_file in "$drm_dir"/card*/device/vendor; do
        [[ -r $vendor_file ]] || continue
        vendor=$(<"$vendor_file")
        case ${vendor,,} in
            0x10de) has_nvidia=1 ;;
            0x1002) has_amd=1 ;;
        esac
    done
    # Prefer NVIDIA on hybrid systems (e.g. AMD iGPU + discrete RTX dGPU) unless overridden.
    if ((has_nvidia)); then
        printf 'nvidia\n'
    elif ((has_amd)); then
        printf 'amd\n'
    else
        printf 'unknown\n'
    fi
}

proton_has_fsr4() {
    [[ -f $1/proton ]] &&
        grep -q 'PROTON_FSR4_UPGRADE' "$1/proton" 2>/dev/null &&
        grep -aq 'UpdateFfxApiProviderEx' "$1/files/lib/wine/x86_64-windows/amdxc64.dll" 2>/dev/null
}

# vkd3d-proton < 5706 uses the older dxil-spirv structurizer, which can emit
# invalid SPIR-V for title shaders and crash NVIDIA/AMD shader compilers.
proton_translator_state() {
    local lib ver
    for lib in files/lib files/lib64 dist/lib dist/lib64; do
        [[ -r $1/$lib/wine/vkd3d-proton/version ]] || continue
        ver=$(<"$1/$lib/wine/vkd3d-proton/version")
        if [[ $ver =~ \(vkd3d-1\.1-([0-9]+)-g[0-9a-f]+\) ]]; then
            if ((10#${BASH_REMATCH[1]} < 5706)); then
                printf 'old\n'
            else
                printf 'fixed\n'
            fi
            return 0
        fi
    done
    printf 'unknown\n'
}

ge_proton_version() {
    local cand=$1 ver
    if [[ -r $cand/version ]]; then
        ver=$(<"$cand/version")
        if [[ $ver =~ GE-Proton([0-9]+)-([0-9]+) ]]; then
            printf '%s %s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
            return 0
        fi
    fi
    if [[ ${cand##*/} =~ ^GE-Proton([0-9]+)-([0-9]+)($|[-.]) ]]; then
        printf '%s %s\n' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
        return 0
    fi
    return 1
}

cachyos_proton_date() {
    local cand=$1 name=${1##*/} ver
    if [[ -r $cand/version ]]; then
        ver=$(<"$cand/version")
        if [[ ${ver,,} =~ cachyos-[0-9]+\.[0-9]+-([0-9]{8})($|[-.[:space:]]) ]]; then
            printf '%s\n' "${BASH_REMATCH[1]}"
            return 0
        fi
    fi
    if [[ ${name,,} =~ cachyos-[0-9]+\.[0-9]+-([0-9]{8})($|[-.]) ]]; then
        printf '%s\n' "${BASH_REMATCH[1]}"
        return 0
    fi
    return 1
}

find_proton() {
    local root vdf lib candidate state major minor cachy_date gpu
    local best_major=-1 best_minor=-1 old_ge_major=-1 old_ge_minor=-1
    local best_cachy=-1 old_cachy=-1
    local best='' old_ge='' experimental='' old_experimental=''
    local fixed_cachy='' fallback_cachy='' unversioned=''
    local -a base_roots=(
        "$HOME/.local/share/Steam"
        "$HOME/.steam/root"
        "$HOME/.steam/steam"
        "$HOME/.var/app/com.valvesoftware.Steam/.local/share/Steam"
    )
    local -a steam_roots=()
    local -A seen_roots=()

    if [[ -n ${PROTONPATH:-} ]]; then
        [[ -f $PROTONPATH/proton && -x $PROTONPATH/proton ]] ||
            die "PROTONPATH must name an installed Proton directory containing executable proton: $PROTONPATH"
        linux_path "$PROTONPATH"
        return
    fi

    for root in "${base_roots[@]}"; do
        if [[ -z ${seen_roots["$root"]:-} ]]; then
            seen_roots["$root"]=1
            steam_roots+=("$root")
        fi
        [[ -d $root ]] || continue
        for vdf in "$root/steamapps/libraryfolders.vdf" "$root/config/libraryfolders.vdf"; do
            [[ -r $vdf ]] || continue
            while IFS= read -r lib; do
                [[ $lib == /* && -d $lib && $lib != *$'\r'* && $lib != *$'\n'* ]] || continue
                if [[ -z ${seen_roots["$lib"]:-} ]]; then
                    seen_roots["$lib"]=1
                    steam_roots+=("$lib")
                fi
            done < <(sed -n 's/^[[:space:]]*"path"[[:space:]]*"\([^"]*\)".*/\1/p' "$vdf" | sed 's/\\\\/\//g')
        done
    done
    if [[ -z ${seen_roots["/usr/share/steam"]:-} ]]; then
        steam_roots+=("/usr/share/steam")
    fi

    gpu=$(detect_gpu_vendor)
    for root in "${steam_roots[@]}"; do
        for candidate in "$root"/compatibilitytools.d/*; do
            [[ -f $candidate/proton && -x $candidate/proton ]] || continue
            state=$(proton_translator_state "$candidate")
            if read -r major minor < <(ge_proton_version "$candidate"); then
                major=$((10#$major))
                minor=$((10#$minor))
                if [[ $state != old ]] && ((major > 11 || (major == 11 && minor >= 16))); then
                    if ((major > best_major || (major == best_major && minor > best_minor))); then
                        best=$candidate
                        best_major=$major
                        best_minor=$minor
                    fi
                elif ((major > old_ge_major || (major == old_ge_major && minor > old_ge_minor))); then
                    old_ge=$candidate
                    old_ge_major=$major
                    old_ge_minor=$minor
                fi
            elif [[ ${candidate##*/} == GE-Proton* ]]; then
                if [[ -z $unversioned ]]; then
                    unversioned=$candidate
                fi
            elif read -r cachy_date < <(cachyos_proton_date "$candidate"); then
                cachy_date=$((10#$cachy_date))
                if [[ $state != old ]] && ((cachy_date >= 20261120)); then
                    if ((cachy_date > best_cachy)); then
                        fixed_cachy=$candidate
                        best_cachy=$cachy_date
                    fi
                elif ((cachy_date > old_cachy)); then
                    fallback_cachy=$candidate
                    old_cachy=$cachy_date
                fi
            elif [[ ${candidate##*/} == [Pp]roton-[Cc]achy[Oo][Ss]* ]]; then
                if [[ $state == fixed && -z $fixed_cachy ]]; then
                    fixed_cachy=$candidate
                elif [[ -z $fallback_cachy ]]; then
                    fallback_cachy=$candidate
                fi
            fi
        done
        candidate="$root/steamapps/common/Proton - Experimental"
        if [[ -f $candidate/proton && -x $candidate/proton ]]; then
            state=$(proton_translator_state "$candidate")
            if [[ $state == old ]]; then
                old_experimental=${old_experimental:-$candidate}
            elif [[ -z $experimental ]]; then
                experimental=$candidate
            fi
        fi
    done

    if [[ -n $best ]]; then
        linux_path "$best"
    elif [[ $gpu == amd && -n $fixed_cachy ]] && proton_has_fsr4 "$fixed_cachy"; then
        linux_path "$fixed_cachy"
    elif [[ -n $experimental ]]; then
        linux_path "$experimental"
    elif [[ -n $fixed_cachy ]]; then
        linux_path "$fixed_cachy"
    elif [[ -n $old_ge || -n $unversioned || -n $old_experimental || -n $fallback_cachy ]]; then
        candidate=${old_ge:-${unversioned:-${old_experimental:-$fallback_cachy}}}
        printf 'VODKA: Using %s. Prefer GE-Proton 11-16 or later, or Proton Experimental.\n' "${candidate##*/}" >&2
        linux_path "$candidate"
    else
        die 'Install GE-Proton or Proton Experimental and set PROTONPATH to its directory.'
    fi
}

# An x86 DLL in the 64-bit search path can have the expected name. Verify
# the DOS header, PE signature, AMD64 machine and PE32+ optional header.
is_x64_pe() {
    local pe
    [[ $(od -An -tx1 -N2 -- "$1" | tr -d '[:space:]') == 4d5a ]] || return 1
    pe=$(od -An -tu4 -j60 -N4 -- "$1" | tr -d '[:space:]') || return 1
    [[ $pe =~ ^[0-9]+$ && $pe -ge 64 ]] || return 1
    [[ $(od -An -tx1 -j"$pe" -N6 -- "$1" | tr -d '[:space:]') == 504500006486 &&
       $(od -An -tx1 -j"$((pe + 24))" -N2 -- "$1" | tr -d '[:space:]') == 0b02 ]]
}

# Plain Wine also ships DLLs with these filenames. Detect the builtin marker
# in the DOS stub so an unconfigured Wine prefix fails with a useful message.
check_wine_dll() {
    local dll=$bin/$1.dll
    [[ -f $dll ]] || dll=$WINEPREFIX/drive_c/windows/system32/$1.dll
    if [[ ! -f $dll || ! -s $dll || ! -r $dll ]] || ! is_x64_pe "$dll" 2>/dev/null ||
        dd if="$dll" bs=16 skip=4 count=1 status=none | LC_ALL=C grep -aqFx 'Wine builtin DLL'; then
        die "Missing native $1.dll. Configure x64 vkd3d-proton (D3D12) and DXVK (DXGI) in $WINEPREFIX or beside vodka.exe."
    fi
}

runner_paths() {
    local base
    [[ ${HOME:-} == /* ]] || die 'Set HOME to an absolute Linux path.'
    [[ ${XDG_DATA_HOME:-} == /* ]] || XDG_DATA_HOME=$HOME/.local/share
    [[ ${XDG_CACHE_HOME:-} == /* ]] || XDG_CACHE_HOME=$HOME/.cache
    base=$XDG_DATA_HOME/vodka
    data=$(state_path "${LARP_LINUX_DATA:-${LARP_DATA_DIR:-$base/data}}")
    cache=$(state_path "${LARP_LINUX_CACHE:-${LARP_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/vodka}}")
    runner=${VODKA_RUNNER:-proton}
    WINEPREFIX=$(state_path "${WINEPREFIX:-$base/$runner}")
    export WINEPREFIX
    [[ $data/ != "$cache/"* && $cache/ != "$data/"* ]] ||
        die 'Choose separate directories for saves and cache.'
    [[ $WINEPREFIX/ != "$cache/"* && $WINEPREFIX/ != "$data/"* &&
       $cache/ != "$WINEPREFIX/"* && $data/ != "$WINEPREFIX/"* ]] ||
        die 'Keep the Wine prefix separate from saves and cache.'
    case $runner in
        proton)
            [[ -z ${PROTONPATH:-} || $PROTONPATH == /* ]] || die 'Use an absolute Linux path for PROTONPATH.'
            PROTONPATH=$(find_proton)
            export PROTONPATH GAMEID=${GAMEID:-umu-default}
            command_path=$(type -P umu-run) || die 'Install umu-launcher to provide umu-run.'
            ;;
        wine)
            [[ ${WINE:-} != */* || $WINE == /* ]] || die 'Use an absolute Linux path for WINE.'
            [[ ${WINE:-} != *$'\n'* && ${WINE:-} != *$'\r'* ]] || die 'Invalid Wine path.'
            command_path=$(type -P "${WINE:-wine}") || die 'Install Wine or set WINE to its executable.'
            [[ -d $WINEPREFIX/drive_c && $WINEPREFIX/dosdevices/z: -ef / ]] ||
                die 'Select an initialized 64-bit Wine prefix with a Z: mapping to / using WINEPREFIX.'
            check_wine_dll d3d12
            check_wine_dll d3d12core
            check_wine_dll dxgi
            ;;
        *) die 'VODKA_RUNNER must be proton or wine.' ;;
    esac
    command_path=$(realpath -s -- "$command_path")
}

preflight() {
    local dxil
    layout
    [[ $(uname -m) == x86_64 ]] || die 'The portable build requires x86-64 Linux.'
    if [[ -r /proc/cpuinfo ]] && ! grep -qw avx2 /proc/cpuinfo; then
        die 'The portable build requires an x86-64-v3 processor with AVX2.'
    fi
    for dxil in "$shaders"/*.dxil; do
        [[ -f $dxil && -s $dxil ]] || die "Missing or empty compiled shaders in $shaders. Extract the full ZIP."
    done
    runner_paths
    if ! matches_hash "$compiler" "$compiler_sha"; then
        [[ ! -e $compiler && ! -L $compiler ]] || die "Unexpected compiler at $compiler. Use a clean VODKA folder."
        matches_hash "$WINEPREFIX/drive_c/windows/system32/d3dcompiler_47.dll" "$compiler_sha" ||
            matches_hash "$WINEPREFIX/pfx/drive_c/windows/system32/d3dcompiler_47.dll" "$compiler_sha" ||
            die 'Missing Microsoft shader compiler. Run bash linux/setup.sh --install-compiler.'
    fi
}

# Make non-home drives visible inside the Steam runtime container.
expose_paths() {
    local path
    for path in "$@"; do
        case $path in
            /run/media/*) ;; # Removable game libraries, including Steam Deck microSD
            /|/home/*|/usr/*|/run/*|/tmp/*|/nix/*|/etc/*|/dev/*|/sys/*|/proc/*) continue ;;
        esac
        case ":${PRESSURE_VESSEL_FILESYSTEMS_RW:-}:" in *":$path:"*) continue ;; esac
        export PRESSURE_VESSEL_FILESYSTEMS_RW="${PRESSURE_VESSEL_FILESYSTEMS_RW:+$PRESSURE_VESSEL_FILESYSTEMS_RW:}$path"
    done
}

# Expose resolved parent folders of symlinked runtime DLLs (e.g. external DLSS/FSR links).
expose_runtime_symlinks() {
    local dir dll target
    for dir in "$@"; do
        [[ -d $dir ]] || continue
        for dll in "$dir"/*.[dD][lL][lL]; do
            [[ -L $dll ]] || continue
            target=$(linux_path "$dll") || continue
            expose_paths "$(dirname -- "$target")"
        done
    done
}
