<#
.SYNOPSIS
    Launch the installed GTA VI title through VODKA with optimized runtime
    paths and a chosen console model (Series S = lighter, recommended for
    8 GB cards at 1440p).

.DESCRIPTION
    Wires the runtimes installed under VodkaDir into the environment
    (LARP_DLSS_PATH, LARP_STREAMLINE_DIR, LARP_MFG_UNLOCKER, LARP_FSR_PATH,
    portable LARP_DATA_DIR / LARP_CACHE_DIR) and starts:

        vodka.exe run <GameExe> --execute --console <Console> [--stream-budget MB] -- [-skipToIIS]

    Use -Prewarm to translate/prepare shaders into the disk cache first
    (needs the game files, takes a few minutes once, removes first-visit
    stutter). Logs go to <VodkaDir>\logs.

    Place this script in <vodka>\optimize\ beside the vodkadir layout
    (vodka.exe in the parent folder). Saves and settings stay in the portable
    data folder <VodkaDir>\data\<title id> (created by VODKA on first run).

.PARAMETER GameExe
    Full path to the title's Xbox Series executable (game_scarlett_master.exe).
    If omitted, LARP_GAME_DIR\game_scarlett_master.exe is used.

.PARAMETER Console
    series-s (default, lighter for 8 GB cards at 1440p) or series-x.

.PARAMETER StreamBudgetMB
    Optional --stream-budget <MB>: lowers texture/geometry category budgets.

.PARAMETER CardBudgetMB
    Optional --card-budget <MB>: overrides the card memory budget the layer goes by.

.PARAMETER Resolution
    Output resolution (LARP_RESOLUTION). Default 2560x1440. VODKA takes
    resolution only at launch, not from settings.ini; if the title's saved
    output size differs from the display (for example 1920x1080 saved on a
    2560x1440 monitor), the swap chain stays at the saved size and the picture
    is stretched. Pass '' to keep the title's saved size.

.PARAMETER FrameRateCap
    Optional LARP_FRAME_RATE cap in FPS. Default 60 (the game's own cap is 30);
    0 leaves it unset so settings.ini (frame_rate = 60) decides.

.PARAMETER ShowIntro
    Keep the title's intro movies. By default they are skipped (-skipToIIS).

.PARAMETER DlssPreset
    DLSS model preset (LARP_DLSS_PRESET): L, M, K, J, E, D or C. Default L
    (DLSS 4.5 2nd-gen transformer; VODKA's own default is K). '' leaves the
    VODKA default.

.PARAMETER DlssInt8
    DLSS INT8 Accelerator mode (LARP_DLSS_INT8): auto-int8, auto-perf,
    m-int8, m-perf, l-int8 or l-perf (needs <VodkaDir>\dlss-int8, installed by
    scripts\get-runtimes.ps1 -Components DLSSINT8). '' leaves it off. With
    LARP_MFG_UNLOCKER set, the INT8 package provides frame generation instead
    of MFG-Unlocker (they cannot share a process).

.PARAMETER Sharpener
    Sharpening filter (LARP_SHARPENER): rcas (default), cas (needs DLSS) or
    nis. '' leaves VODKA's default (rcas).

.PARAMETER Sharpening
    Sharpening strength (LARP_SHARPENING), overrides upscaler_sharpening in
    settings.ini: auto (default; follows the upscaler scale: DLAA 0.15,
    Ultra Quality 0.39, Quality 0.50, Balanced 0.59, Performance 0.68,
    Ultra Performance 0.85), off, or a number 0..1. '' leaves settings.ini.

.PARAMETER SubrenderWorkers
    Recording/subrender worker threads (LARP_SUBRENDER_WORKERS), 5 to 8.
    0 leaves VODKA's automatic choice.

.PARAMETER DataDir
    Optional LARP_DATA_DIR override. Default: <VodkaDir>\data when present.

.PARAMETER CacheDir
    Optional LARP_CACHE_DIR override. Default: <VodkaDir>\cache when present.

.PARAMETER DstorageCacheGB
    Cap for VODKA's DirectStorage decoded cache (LARP_DSTORAGE_CACHE_GB).
    Default 16 (GiB). Without the cap VODKA allows the decoded cache to grow
    much larger (it exceeded 9 GiB on a test machine). 0 = leave unset.

.PARAMETER Prewarm
    Run `vodka.exe prepare-shaders <GameDir> --pipelines` before launching.

.PARAMETER PrepareOnly
    Only prepare shaders, do not start the game.

.PARAMETER DryRun
    Print what would be executed without running it.

.EXAMPLE
    .\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe'
    .\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -Console series-x
    .\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -Prewarm
    .\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -PrepareOnly
#>
[CmdletBinding()]
param(
    [string]$GameExe = '',
    [ValidateSet('series-s', 'series-x')]
    [string]$Console = 'series-s',
    [int]$StreamBudgetMB = 0,
    [int]$CardBudgetMB = 0,
    [string]$Resolution = '2560x1440',
    [int]$FrameRateCap = 60,
    [switch]$ShowIntro,
    [ValidateSet('', 'L', 'M', 'K', 'J', 'E', 'D', 'C')]
    [string]$DlssPreset = 'L',
    [ValidateSet('', 'auto-int8', 'auto-perf', 'm-int8', 'm-perf', 'l-int8', 'l-perf')]
    [string]$DlssInt8 = '',
    [ValidateSet('', 'rcas', 'cas', 'nis')]
    [string]$Sharpener = '',
    [string]$Sharpening = 'auto',
    [ValidateRange(0, 8)]
    [int]$SubrenderWorkers = 0,
    [string]$DataDir = '',
    [string]$CacheDir = '',
    [int]$DstorageCacheGB = 16,
    [switch]$Prewarm,
    [switch]$PrepareOnly,
    [switch]$DryRun
)

$ErrorActionPreference = 'Stop'
$VodkaDir = Split-Path -Parent $PSScriptRoot
$VodkaExe = Join-Path $VodkaDir 'vodka.exe'
if (-not (Test-Path -LiteralPath $VodkaExe)) { throw "vodka.exe not found in $VodkaDir" }
if (-not $GameExe -and $env:LARP_GAME_DIR) { $GameExe = Join-Path $env:LARP_GAME_DIR 'game_scarlett_master.exe' }
if (-not $GameExe) { throw 'GameExe not set: pass -GameExe <path to game_scarlett_master.exe> or set LARP_GAME_DIR' }
if (-not (Test-Path -LiteralPath $GameExe)) { throw "Game executable not found: $GameExe" }

$DlssDir = Join-Path $VodkaDir 'dlss'
$StreamlineDir = Join-Path $VodkaDir 'streamline'
$MfgUnlocker = Join-Path $VodkaDir 'mfg\MFGUnlocker.dll'
$FsrDir = Join-Path $VodkaDir 'fsr'
$LogDir = Join-Path $VodkaDir 'logs'

$missing = @()
foreach ($pair in @(
    @{ Name = 'D3D12 Agility SDK'; Path = (Join-Path $VodkaDir 'D3D12\D3D12Core.dll') },
    @{ Name = 'DLSS Super Resolution'; Path = (Join-Path $DlssDir 'nvngx_dlss.dll') },
    @{ Name = 'DLSS Frame Generation'; Path = (Join-Path $StreamlineDir 'nvngx_dlssg.dll') },
    @{ Name = 'Streamline'; Path = (Join-Path $StreamlineDir 'sl.interposer.dll') },
    @{ Name = 'MFG-Unlocker'; Path = $MfgUnlocker }
)) {
    if (-not (Test-Path -LiteralPath $pair.Path)) { $missing += $pair.Name }
}
if ($missing.Count -gt 0) {
    Write-Host ("[warn] missing runtime files: {0}" -f ($missing -join ', ')) -ForegroundColor Yellow
    Write-Host '       Run: .\scripts\get-runtimes.ps1 -Components D3D12,DLSS,Streamline,MFG,SDL3' -ForegroundColor Yellow
}

# Portable layout: data/ and cache/ beside vodka.exe (takes priority in VODKA).
if (-not $DataDir  -and (Test-Path -LiteralPath (Join-Path $VodkaDir 'data')))  { $DataDir  = Join-Path $VodkaDir 'data' }
if (-not $CacheDir -and (Test-Path -LiteralPath (Join-Path $VodkaDir 'cache'))) { $CacheDir = Join-Path $VodkaDir 'cache' }

$envOverrides = [ordered]@{}
if (Test-Path -LiteralPath $DlssDir)       { $envOverrides['LARP_DLSS_PATH']    = $DlssDir }
if (Test-Path -LiteralPath $StreamlineDir) { $envOverrides['LARP_STREAMLINE_DIR'] = $StreamlineDir }
if (Test-Path -LiteralPath $MfgUnlocker)   { $envOverrides['LARP_MFG_UNLOCKER'] = $MfgUnlocker }
if (Test-Path -LiteralPath $FsrDir)        { $envOverrides['LARP_FSR_PATH']     = $FsrDir }
if ($DataDir)  { $envOverrides['LARP_DATA_DIR']  = $DataDir }
if ($CacheDir) { $envOverrides['LARP_CACHE_DIR'] = $CacheDir }
if ($DstorageCacheGB -gt 0) { $envOverrides['LARP_DSTORAGE_CACHE_GB'] = [string]$DstorageCacheGB }
if ($Resolution) { $envOverrides['LARP_RESOLUTION'] = $Resolution }
if ($FrameRateCap -gt 0) { $envOverrides['LARP_FRAME_RATE'] = [string]$FrameRateCap }
if ($DlssPreset) { $envOverrides['LARP_DLSS_PRESET'] = $DlssPreset }
if ($DlssInt8) { $envOverrides['LARP_DLSS_INT8'] = $DlssInt8 }
if ($Sharpener) { $envOverrides['LARP_SHARPENER'] = $Sharpener }
if ($Sharpening) {
    if ($Sharpening -notin @('auto', 'off') -and $Sharpening -notmatch '^(0(\.\d+)?|1(\.0+)?|\.\d+)$') {
        throw "Sharpening must be auto, off or a number 0..1: $Sharpening"
    }
    $envOverrides['LARP_SHARPENING'] = $Sharpening
}
if ($SubrenderWorkers -gt 0) { $envOverrides['LARP_SUBRENDER_WORKERS'] = [string]$SubrenderWorkers }
foreach ($k in $envOverrides.Keys) { Set-Item -LiteralPath "env:$k" -Value $envOverrides[$k] }

$GameDir = Split-Path -Parent $GameExe

function Invoke-Vodka {
    param(
        [string[]]$VodkaArgs,
        [string]$OutLog,
        [string]$ErrLog
    )
    $p = Start-Process -FilePath $VodkaExe -ArgumentList $VodkaArgs -NoNewWindow -PassThru `
        -RedirectStandardOutput $OutLog -RedirectStandardError $ErrLog
    $null = $p.Handle
    $p.WaitForExit()
    return $p.ExitCode
}

function Show-VodkaSettings {
    param([string]$OutLog, [string]$ErrLog)
    foreach ($f in @($ErrLog, $OutLog)) {
        if (Test-Path -LiteralPath $f) {
            $tail = Get-Content -LiteralPath $f -Tail 6 -ErrorAction SilentlyContinue
            if ($tail) { $tail | ForEach-Object { Write-Host ("  | {0}" -f $_) -ForegroundColor DarkGray } }
        }
    }
}

if ($Prewarm -or $PrepareOnly) {
    $pArgs = @('prepare-shaders', "`"$GameDir`"", '--pipelines')
    Write-Host ("[prewarm] vodka.exe {0}" -f ($pArgs -join ' ')) -ForegroundColor Cyan
    if (-not $DryRun) {
        New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
        $outLog = Join-Path $LogDir 'prewarm.log'
        $errLog = Join-Path $LogDir 'prewarm.err.log'
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $code = Invoke-Vodka -VodkaArgs $pArgs -OutLog $outLog -ErrLog $errLog
        $sw.Stop()
        if ($code -ne 0) {
            Write-Host ("[warn] prepare-shaders exited with code {0} after {1:N0}s; see {2}" -f $code, $sw.Elapsed.TotalSeconds, $errLog) -ForegroundColor Yellow
            Show-VodkaSettings -OutLog $outLog -ErrLog $errLog
        } else {
            Write-Host ("[prewarm] shader cache is warm ({0:N0}s); logs: {1}, {2}" -f $sw.Elapsed.TotalSeconds, $outLog, $errLog) -ForegroundColor Green
        }
    }
    if ($PrepareOnly) { return }
}

$runArgs = @('run', "`"$GameExe`"", '--execute', '--console', $Console)
if ($StreamBudgetMB -gt 0) { $runArgs += @('--stream-budget', [string]$StreamBudgetMB) }
if ($CardBudgetMB -gt 0)   { $runArgs += @('--card-budget', [string]$CardBudgetMB) }
if (-not $ShowIntro)       { $runArgs += @('--', '-skipToIIS') }

Write-Host ("[launch] vodka.exe {0}" -f ($runArgs -join ' ')) -ForegroundColor Cyan
Write-Host ("         console={0}  resolution={1}  dlssPreset={2}  dlssInt8={3}  sharpener={4}  sharpening={5}  subrender={6}  data={7}  cache={8}" -f $Console, $(if ($Resolution) { $Resolution } else { 'title default' }), $(if ($DlssPreset) { $DlssPreset } else { 'vodka default' }), $(if ($DlssInt8) { $DlssInt8 } else { 'off' }), $(if ($Sharpener) { $Sharpener } else { 'rcas' }), $(if ($Sharpening) { $Sharpening } else { 'settings.ini' }), $(if ($SubrenderWorkers -gt 0) { $SubrenderWorkers } else { 'auto' }), $DataDir, $CacheDir)
Write-Host '         upscaler/frame-gen/frame-rate come from settings.ini'
if ($DryRun) {
    Write-Host '         (dry run: not started)' -ForegroundColor Yellow
    return
}

New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
$outLog = Join-Path $LogDir 'play.log'
$errLog = Join-Path $LogDir 'play.err.log'
$sw = [Diagnostics.Stopwatch]::StartNew()
$code = Invoke-Vodka -VodkaArgs $runArgs -OutLog $outLog -ErrLog $errLog
$sw.Stop()
Write-Host ("[exit] code {0} after {1:N0}s; logs: {2}, {3}" -f $code, $sw.Elapsed.TotalSeconds, $outLog, $errLog)
if ($code -ne 0) { Show-VodkaSettings -OutLog $outLog -ErrLog $errLog }
exit $code
