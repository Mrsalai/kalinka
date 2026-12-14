#requires -Version 5.1

<#
.SYNOPSIS
Builds vodka.exe with LLVM profile-guided optimisation in three stages: Instrument, Merge, Build.
.DESCRIPTION
Instrument  Builds an instrumented vodka.exe (-Cprofile-generate, x86-64-v3, fat LTO, one
            codegen unit, --features pgo-instrument) into its own target folder and prints how
            to record profiles. It never starts the game.
Merge       Merges the recorded .profraw files with llvm-profdata (found in the Rust
            sysroot's llvm-tools, then LLVM, then PATH) into one .profdata, checks it and
            prints its function and counter totals.
Build       Builds the optimised vodka.exe (-Cprofile-use, x86-64-v3, fat LTO, one codegen
            unit) into its own target folder.

Both builds carry a VODKA-BUILD-ID of the commit and the build time (apps\larp\build.rs),
are checked for exactly that ID, for the _Mtx_init_in_situ import that
_DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR (crates\larp-gpu\build.rs) gives D3D12MA's mutexes, and
for the presence (Instrument) or absence (Build) of the profile runtime, as
scripts\build-release.ps1 checks its builds. Package a PGO build with build-release.ps1's
rules (see docs\performance-benchmarks.md).

The title ends its process with TerminateProcess, which skips the profile runtime's write
at exit. The pgo-instrument feature (Instrument only) writes the profile just before that
call (crates\larp-hle\src\modules\lifecycle.rs, flush_profile). Merge still reports when
no profile was written (a crash, a kill or a device removal).
.PARAMETER Stage
Instrument, Merge or Build.
.PARAMETER ProfileDir
Where instrumented runs write .profraw files. Default: target\pgo\profiles in the checkout.
.PARAMETER MergedProfile
The merged profile. Default: target\pgo\vodka-merged.profdata in the checkout.
.PARAMETER TargetDir
Cargo output folder. Defaults: target\pgo-instrument (Instrument), target\pgo-use (Build).
.PARAMETER LlvmProfdata
llvm-profdata.exe to use. Defaults to LLVM_PROFDATA, then discovery.
.PARAMETER Force
Instrument: move .profraw files left in ProfileDir by an earlier build aside instead of refusing.
Merge: replace an existing merged profile.
.PARAMETER AllowDirty
Build: allow a checkout with uncommitted changes (test builds only).
.PARAMETER DryRun
Prints what each stage would run and checks what it can without compiling, merging, writing
files or starting the game.
.EXAMPLE
.\scripts\build-pgo.ps1 -Stage Instrument
.EXAMPLE
.\scripts\build-pgo.ps1 -Stage Merge
.EXAMPLE
.\scripts\build-pgo.ps1 -Stage Build -DryRun
#>
[CmdletBinding()]
param(
    [ValidateSet('Instrument', 'Merge', 'Build')]
    [string]$Stage,
    [string]$ProfileDir,
    [string]$MergedProfile,
    [string]$TargetDir,
    [string]$LlvmProfdata = $env:LLVM_PROFDATA,
    [switch]$Force,
    [switch]$AllowDirty,
    [switch]$DryRun,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
if ($Help -or -not $Stage) {
    Get-Help $PSCommandPath -Detailed
    if ($Help) { return }
    throw 'Pass -Stage Instrument, Merge or Build.'
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$targetTriple = 'x86_64-pc-windows-msvc'
$targetCpu = 'x86-64-v3'
function Resolve-Full([string]$Path) {
    $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
}
if (-not $ProfileDir) { $ProfileDir = Join-Path $repo 'target\pgo\profiles' }
if (-not $MergedProfile) { $MergedProfile = Join-Path $repo 'target\pgo\vodka-merged.profdata' }
if (-not $TargetDir) {
    $TargetDir = Join-Path $repo $(if ($Stage -eq 'Instrument') { 'target\pgo-instrument' } else { 'target\pgo-use' })
}
$ProfileDir = Resolve-Full $ProfileDir
$MergedProfile = Resolve-Full $MergedProfile
$TargetDir = Resolve-Full $TargetDir
$exe = Join-Path $TargetDir "$targetTriple\release\vodka.exe"
$instrumentedInfo = Join-Path $ProfileDir 'instrumented-build.json'
$mergedInfo = "$MergedProfile.json"

function Write-Step([string]$Text) { Write-Host "[$Stage] $Text" }

# PowerShell 7 binds a $null argument to an empty string; remove the variable instead.
function Set-ProcessEnvironmentVariable([string]$Name, $Value) {
    if ($null -eq $Value) {
        Remove-Item -LiteralPath "Env:$Name" -ErrorAction SilentlyContinue
    } else {
        [Environment]::SetEnvironmentVariable($Name, [string]$Value, 'Process')
    }
}

# Runs a native command in a folder with extra environment variables, restoring them after.
function Invoke-Native([string]$Dir, [hashtable]$Env, [scriptblock]$Command) {
    $previous = @{}
    Push-Location -LiteralPath $Dir
    try {
        foreach ($name in $Env.Keys) {
            $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
            Set-ProcessEnvironmentVariable $name $Env[$name]
        }
        # Windows PowerShell turns native progress on stderr into error records.
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = $null
        & $Command
        if ($null -eq $global:LASTEXITCODE) { throw "A command in '$Dir' did not run." }
        if ($global:LASTEXITCODE -ne 0) { throw "A command in '$Dir' failed with exit code $global:LASTEXITCODE." }
    } finally {
        Pop-Location
        foreach ($name in $previous.Keys) {
            Set-ProcessEnvironmentVariable $name $previous[$name]
        }
    }
}

# Output lines of a native command, or $null when it cannot run or fails.
function Get-NativeOutput([string]$Dir, [string]$Program, [string[]]$Arguments) {
    Push-Location -LiteralPath $Dir
    $preference = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $global:LASTEXITCODE = $null
        $lines = @(& $Program @Arguments 2>$null | ForEach-Object { "$_" })
        if ($global:LASTEXITCODE -ne 0) { return $null }
        return , $lines
    } catch {
        return $null
    } finally {
        $ErrorActionPreference = $preference
        Pop-Location
    }
}

function Find-Dxc {
    if ($env:DXC) {
        $command = Get-Command -Name $env:DXC -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if (-not $command) { throw "DXC points to '$env:DXC', which could not be found." }
        return $command.Source
    }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    foreach ($root in @($kits, 'C:\VulkanSDK')) {
        $relativeDxc = if ($root -eq $kits) { 'x64\dxc.exe' } else { 'Bin\dxc.exe' }
        $versions = Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue |
            Where-Object Name -Match '^\d+\.\d+(\.\d+){0,2}$' |
            Sort-Object { [version]$_.Name } -Descending
        foreach ($version in $versions) {
            $candidate = Join-Path $version.FullName $relativeDxc
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }
    $command = Get-Command -Name dxc.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($command) { return $command.Source }
    throw 'DXC could not be found. Install the Windows or Vulkan SDK, or set DXC to dxc.exe.'
}

# The LLVM major version of the checkout's rustc (rust-toolchain.toml applies in the checkout).
function Get-RustLlvmMajor {
    $lines = Get-NativeOutput $repo 'rustc' @('-vV')
    if ($null -eq $lines) { return $null }
    foreach ($line in $lines) {
        if ($line -match '^LLVM version:\s*(\d+)') { return [int]$Matches[1] }
    }
    $null
}

# llvm-profdata: LlvmProfdata/LLVM_PROFDATA, the Rust sysroot's llvm-tools, LLVM, then PATH.
# Returns @{ Path; Source } or $null.
function Find-LlvmProfdata {
    if ($LlvmProfdata) {
        $command = Get-Command -Name $LlvmProfdata -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if (-not $command) { throw "llvm-profdata '$LlvmProfdata' could not be found." }
        return @{ Path = $command.Source; Source = 'LlvmProfdata/LLVM_PROFDATA' }
    }
    $sysroot = Get-NativeOutput $repo 'rustc' @('--print', 'sysroot')
    if ($sysroot -and $sysroot[0]) {
        $hostTriple = $targetTriple
        $verbose = Get-NativeOutput $repo 'rustc' @('-vV')
        if ($verbose) {
            foreach ($line in $verbose) { if ($line -match '^host:\s*(\S+)') { $hostTriple = $Matches[1] } }
        }
        $candidate = Join-Path $sysroot[0].Trim() "lib\rustlib\$hostTriple\bin\llvm-profdata.exe"
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return @{ Path = $candidate; Source = 'Rust sysroot (llvm-tools)' } }
    }
    foreach ($root in @($env:LLVM_PATH, (Join-Path $env:ProgramFiles 'LLVM'))) {
        if (-not $root) { continue }
        $candidate = Join-Path $root 'bin\llvm-profdata.exe'
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return @{ Path = $candidate; Source = 'LLVM install' } }
    }
    $command = Get-Command -Name llvm-profdata -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($command) { return @{ Path = $command.Source; Source = 'PATH' } }
    $null
}

function Get-Commit {
    $commit = Get-NativeOutput $repo 'git' @('-C', $repo, 'rev-parse', 'HEAD')
    if (-not $commit -or $commit[0].Trim() -notmatch '^[0-9a-f]{40}$') { throw 'Could not read the checkout commit.' }
    $commit[0].Trim()
}

function Get-DirtyStatus {
    $status = Get-NativeOutput $repo 'git' @('-C', $repo, 'status', '--porcelain=v1', '--untracked-files=all')
    if ($null -eq $status) { throw 'Could not check the checkout for uncommitted changes.' }
    # As build-release.ps1: only the seven untracked local icon drafts are exempt.
    @($status | Where-Object { $_ -and $_ -cnotmatch '^\?\? launcher/src-tauri/icons/icon-[1-7]\.png$' })
}

# The build IDs (`VODKA-BUILD-ID:<commit12>-<yyyyMMddHHmmss>;`) in an executable's bytes.
function Get-BuildIds([string]$Text) {
    @([regex]::Matches($Text, 'VODKA-BUILD-ID:([0-9a-f]{12}-\d{14});') | ForEach-Object { $_.Groups[1].Value } |
        Select-Object -Unique)
}

# Checks a built vodka.exe: the build ID, the _Mtx_init_in_situ import, and whether the
# LLVM profile runtime is in it (its LLVM_PROFILE_FILE text).
function Assert-Executable([string]$Path, [string]$BuildId, [bool]$Instrumented) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { throw "The build left no executable at '$Path'." }
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($Path))
    $ids = @(Get-BuildIds $text)
    if ($ids.Count -ne 1 -or $ids[0] -ne $BuildId) {
        $found = if ($ids.Count) { $ids -join ', ' } else { 'none' }
        throw "'$Path' has build ID $found, expected ${BuildId}: a stale or foreign build."
    }
    if (-not $text.Contains('_Mtx_init_in_situ')) {
        throw "'$Path' does not import _Mtx_init_in_situ: D3D12MA was built without _DISABLE_CONSTEXPR_MUTEX_CONSTRUCTOR."
    }
    $runtime = $text.Contains('LLVM_PROFILE_FILE')
    if ($Instrumented -and -not $runtime) { throw "'$Path' has no LLVM profile runtime: it is not instrumented." }
    if (-not $Instrumented -and $runtime) { throw "'$Path' contains the LLVM profile runtime: an instrumented build, not a PGO one." }
    Write-Step "checked $Path`: build $BuildId, _Mtx_init_in_situ imported, profile runtime $(if ($runtime) { 'present' } else { 'absent' })"
}

# cargo with the release script's settings plus PGO flags. CARGO_ENCODED_RUSTFLAGS
# (0x1F-separated) keeps a profile path with spaces in one argument.
function Invoke-CargoBuild([string[]]$RustFlags, [string]$BuildId, [string[]]$Features = @()) {
    $environment = [ordered]@{
        RUSTFLAGS = $null
        CARGO_ENCODED_RUSTFLAGS = ($RustFlags -join [char]0x1f)
        CARGO_TARGET_DIR = $TargetDir
        CARGO_PROFILE_RELEASE_LTO = 'fat'
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
        VODKA_BUILD_ID = $BuildId
    }
    $cargoArgs = @('build', '--release', '--locked', '-p', 'larp', '--target', $targetTriple)
    if ($Features.Count) { $cargoArgs += @('--features', ($Features -join ',')) }
    $command = 'cargo ' + ($cargoArgs -join ' ')
    foreach ($name in $environment.Keys) {
        $shown = if ($name -eq 'CARGO_ENCODED_RUSTFLAGS') { $RustFlags -join ' ' } else { $environment[$name] }
        if ($null -eq $shown) { $shown = '<unset>' }
        Write-Step "  $name = $shown"
    }
    if ($DryRun) {
        $dxcText = try { Find-Dxc } catch { "<not found: $($_.Exception.Message)>" }
        Write-Step "  DXC = $dxcText"
        Write-Step "dry run: would run '$command' in $repo"
        return
    }
    $environment['DXC'] = Find-Dxc
    $table = @{}
    foreach ($name in $environment.Keys) { $table[$name] = $environment[$name] }
    Write-Step "running '$command' (fat LTO with one codegen unit takes a while)"
    Invoke-Native $repo $table { cargo @cargoArgs }
}

function New-BuildId([string]$Commit) {
    $Commit.Substring(0, 12) + '-' + (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmmss')
}

function Write-JsonFile([string]$Path, $Value) {
    $part = "$Path.part"
    [IO.File]::WriteAllText($part, ($Value | ConvertTo-Json -Depth 4), (New-Object Text.UTF8Encoding $false))
    Move-Item -LiteralPath $part -Destination $Path -Force
}

function Get-ProfrawFiles {
    if (-not (Test-Path -LiteralPath $ProfileDir -PathType Container)) { return , @() }
    , @(Get-ChildItem -LiteralPath $ProfileDir -File -Filter '*.profraw' | Sort-Object Name)
}

$commit = Get-Commit
Write-Step "checkout $repo at $($commit.Substring(0, 12))$(if ($DryRun) { ' (dry run: nothing is built, merged or written)' })"

switch ($Stage) {
    'Instrument' {
        $dirty = Get-DirtyStatus
        if ($dirty) { Write-Warning "Uncommitted changes: the profile will describe this working tree, not $($commit.Substring(0, 12))." }
        $old = Get-ProfrawFiles
        if ($old.Count) {
            if (-not $Force) {
                throw "$($old.Count) .profraw file(s) from an earlier build are in '$ProfileDir'. Merge them first or pass -Force to move them aside."
            }
            $aside = Join-Path $ProfileDir ('stale-' + (Get-Date).ToString('yyyyMMdd-HHmmss'))
            if ($DryRun) {
                Write-Step "dry run: would move $($old.Count) .profraw file(s) to $aside"
            } else {
                New-Item -ItemType Directory -Path $aside -Force | Out-Null
                foreach ($file in $old) { Move-Item -LiteralPath $file.FullName -Destination $aside }
                Write-Step "moved $($old.Count) earlier .profraw file(s) to $aside"
            }
        }
        $buildId = New-BuildId $commit
        Write-Step "instrumented build $buildId into $TargetDir"
        # The runtime names the files from LLVM_PROFILE_FILE when it is set (see the
        # instructions below); this default is its fallback.
        $flags = @("-Ctarget-cpu=$targetCpu", "-Cprofile-generate=$ProfileDir")
        if (-not $DryRun) { New-Item -ItemType Directory -Path $ProfileDir -Force | Out-Null }
        # pgo-instrument: the profile is written before the title's TerminateProcess
        # (crates\larp-hle\src\modules\lifecycle.rs, flush_profile).
        Invoke-CargoBuild $flags $buildId @('pgo-instrument')
        if (-not $DryRun) {
            Assert-Executable $exe $buildId $true
            Write-JsonFile $instrumentedInfo ([ordered]@{
                build_id = $buildId; commit = $commit; dirty = [bool]$dirty; executable = $exe
                built_utc = (Get-Date).ToUniversalTime().ToString('o')
            })
        }
        $pattern = Join-Path $ProfileDir 'vodka-%p-%m.profraw'
        Write-Host ''
        Write-Host 'Record the training sessions (this script does not start the game):'
        Write-Host "  1. Copy the install folder and put the instrumented $exe in the copy as vodka.exe."
        Write-Host '     Use a copy of a warm shader and pipeline cache so the sessions train play, not compilation.'
        Write-Host '  2. In a PowerShell window, set where each process writes its profile:'
        Write-Host "       `$env:LLVM_PROFILE_FILE = '$pattern'"
        Write-Host '     Start vodka-launcher.exe (or vodka.exe run ... --execute) from that window so the game inherits it.'
        Write-Host '  3. Play three sessions of 5-10 minutes each, one per launch:'
        Write-Host '       - Prologue: from the save at its start through the first scripted sequence.'
        Write-Host '       - Dense city: walk the busiest district (7000+ draws/frame on the frame lines).'
        Write-Host '       - Fast driving: drive at speed across districts so streaming and pipeline creation run.'
        Write-Host '  4. Quit from the title menu and let the process end. A crash, a kill or a device removal'
        Write-Host '     writes no profile. The instrumented build is slower: its frame rates are not results.'
        Write-Host "  5. Check that '$ProfileDir' holds a non-empty .profraw per session, then run:"
        Write-Host '       .\scripts\build-pgo.ps1 -Stage Merge'
        Write-Host ''
        Write-Host 'This build has the pgo-instrument feature: it writes its profile just before the title''s'
        Write-Host 'TerminateProcess, which would otherwise skip the profile runtime''s write at exit.'
    }

    'Merge' {
        $found = Find-LlvmProfdata
        if (-not $found) {
            $message = 'llvm-profdata was not found. Install the Rust toolchain''s copy with ' +
                '''rustup component add llvm-tools'' in the checkout, or set LLVM_PROFDATA.'
            if ($DryRun) { Write-Warning $message } else { throw $message }
        } else {
            Write-Step "llvm-profdata: $($found.Path) ($($found.Source))"
            $rustLlvm = Get-RustLlvmMajor
            $version = Get-NativeOutput $repo $found.Path @('--version')
            $toolLlvm = $null
            if ($version) { foreach ($line in $version) { if ($line -match 'LLVM version\s*:?\s*(\d+)') { $toolLlvm = [int]$Matches[1] } } }
            if ($rustLlvm -and $toolLlvm -and $rustLlvm -ne $toolLlvm) {
                Write-Warning "llvm-profdata is LLVM $toolLlvm but rustc uses LLVM $rustLlvm; it may refuse the .profraw format. Prefer the sysroot's llvm-tools."
            } elseif ($rustLlvm -and $toolLlvm) {
                Write-Step "LLVM $toolLlvm, as rustc's"
            }
        }
        $instrumented = $null
        $files = Get-ProfrawFiles
        $empty = @($files | Where-Object Length -EQ 0)
        $files = @($files | Where-Object Length -GT 0)
        foreach ($file in $empty) { Write-Warning "Skipping empty profile '$($file.FullName)' (the session did not end cleanly)." }
        $bytes = ($files | Measure-Object -Property Length -Sum).Sum
        Write-Step "$($files.Count) .profraw file(s) in $ProfileDir ($([math]::Round($bytes / 1MB, 2)) MB)"
        foreach ($file in $files) { Write-Step "  $($file.Name) $([math]::Round($file.Length / 1MB, 2)) MB" }
        if (Test-Path -LiteralPath $instrumentedInfo -PathType Leaf) {
            $instrumented = Get-Content -Raw -LiteralPath $instrumentedInfo | ConvertFrom-Json
            Write-Step "recorded with instrumented build $($instrumented.build_id)"
            if ($instrumented.commit -ne $commit) {
                Write-Warning "The profiles come from commit $($instrumented.commit.Substring(0, 12)), the checkout is at $($commit.Substring(0, 12)). Functions changed since then get no profile."
            }
        }
        if ((Test-Path -LiteralPath $MergedProfile) -and -not $Force -and -not $DryRun) {
            throw "'$MergedProfile' exists. Pass -Force to replace it."
        }
        if ($DryRun) {
            if (-not $files.Count) { Write-Warning "No .profraw files yet in '$ProfileDir'." }
            Write-Step "dry run: would run 'llvm-profdata merge --output=$MergedProfile.part --input-files=<list of $($files.Count)>' then 'show --detailed-summary'"
            return
        }
        if (-not $files.Count) {
            throw "No non-empty .profraw files in '$ProfileDir'. Record sessions with the instrumented build and quit them cleanly. " +
                'If a clean quit wrote nothing, check that the instrumented build has the pgo-instrument feature ' +
                '(-Stage Instrument passes it): without it the title''s TerminateProcess exit skips the profile runtime''s write.'
        }
        $outDir = Split-Path -Parent $MergedProfile
        New-Item -ItemType Directory -Path $outDir -Force | Out-Null
        $part = "$MergedProfile.part"
        $list = "$MergedProfile.inputs.txt"
        [IO.File]::WriteAllLines($list, [string[]]@($files | ForEach-Object { $_.FullName }), (New-Object Text.UTF8Encoding $false))
        try {
            Remove-Item -LiteralPath $part -ErrorAction SilentlyContinue
            $tool = $found.Path
            Invoke-Native $repo @{} { & $tool merge "--output=$part" "--input-files=$list" }
            if (-not (Test-Path -LiteralPath $part -PathType Leaf) -or (Get-Item -LiteralPath $part).Length -eq 0) {
                throw "llvm-profdata wrote no profile at '$part'."
            }
            $summary = Get-NativeOutput $repo $tool @('show', '--detailed-summary', $part)
            if ($null -eq $summary) { throw "llvm-profdata could not read back '$part'." }
            $stats = [ordered]@{}
            foreach ($line in $summary) {
                if ($line -match '^\s*(Total functions|Maximum function count|Maximum internal block count|Total count|Total number of blocks|Instrumentation level)\s*:\s*(.+?)\s*$') {
                    $stats[$Matches[1]] = $Matches[2]
                }
            }
            $functions = 0
            if (-not $stats.Contains('Total functions') -or -not [int64]::TryParse($stats['Total functions'], [ref]$functions) -or $functions -le 0) {
                throw "The merged profile has no functions (llvm-profdata show: $($summary -join ' | '))."
            }
            Move-Item -LiteralPath $part -Destination $MergedProfile -Force
        } finally {
            Remove-Item -LiteralPath $part, $list -ErrorAction SilentlyContinue
        }
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $MergedProfile).Hash.ToLowerInvariant()
        Write-JsonFile $mergedInfo ([ordered]@{
            profile = $MergedProfile; sha256 = $hash; commit = $commit
            instrumented_build = $(if ($instrumented) { $instrumented.build_id } else { $null })
            inputs = @($files | ForEach-Object { $_.Name }); summary = $stats
            merged_utc = (Get-Date).ToUniversalTime().ToString('o')
        })
        $size = [math]::Round((Get-Item -LiteralPath $MergedProfile).Length / 1MB, 2)
        Write-Step "wrote $MergedProfile ($size MB, sha256 $($hash.Substring(0, 16))...)"
        foreach ($key in $stats.Keys) { Write-Step "  $key`: $($stats[$key])" }
        Write-Step 'next: .\scripts\build-pgo.ps1 -Stage Build'
    }

    'Build' {
        $dirty = Get-DirtyStatus
        if ($dirty) {
            $message = "The checkout has uncommitted changes:`n$($dirty -join "`n")`nCommit them or pass -AllowDirty."
            if ($AllowDirty) { Write-Warning 'Building a checkout with uncommitted changes (-AllowDirty).' }
            elseif ($DryRun) { Write-Warning $message }
            else { throw $message }
        }
        if (-not (Test-Path -LiteralPath $MergedProfile -PathType Leaf)) {
            $message = "No merged profile at '$MergedProfile'. Run -Stage Merge first."
            if ($DryRun) { Write-Warning $message } else { throw $message }
        } elseif (Test-Path -LiteralPath $mergedInfo -PathType Leaf) {
            $merged = Get-Content -Raw -LiteralPath $mergedInfo | ConvertFrom-Json
            $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $MergedProfile).Hash.ToLowerInvariant()
            if ($merged.sha256 -ne $hash) { throw "'$MergedProfile' changed after Merge recorded it. Merge again." }
            if ($merged.commit -ne $commit) {
                Write-Warning "The profile was merged at commit $($merged.commit.Substring(0, 12)); building $($commit.Substring(0, 12)). Changed functions are built without a profile; retrain after large changes."
            }
            Write-Step "profile $MergedProfile (sha256 $($hash.Substring(0, 16))..., $($merged.summary.'Total functions') functions)"
        } else {
            Write-Warning "'$mergedInfo' is missing: the profile was not merged by this script."
        }
        $buildId = New-BuildId $commit
        Write-Step "PGO build $buildId into $TargetDir"
        Invoke-CargoBuild @("-Ctarget-cpu=$targetCpu", "-Cprofile-use=$MergedProfile") $buildId
        if (-not $DryRun) {
            Assert-Executable $exe $buildId $false
            Write-Step "built $exe"
            Write-Step 'measure it against the plain release build with scripts\bench-regression.ps1 before shipping it.'
        }
    }
}
