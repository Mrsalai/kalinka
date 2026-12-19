<#
.SYNOPSIS
    Patch VODKA's settings.ini with a tuned quality/FPS profile
    (8 GB RTX card at 2560x1440).

.DESCRIPTION
    Only documented settings.ini keys are written (into the [picture] section):
        frame_rate, upscaler, upscaler_mode, frame_generator, frame_generation, reflex,
        upscaler_sharpening, motion_blur
    (plus ray_reconstruction with -EnableRayReconstruction).

    Output resolution is NOT a settings.ini key in VODKA 0.8.x ("resolution is
    given at the launch (LARP_RESOLUTION), not in this file") - Play-Vodka.ps1
    sets it, default 2560x1440.

    Profiles (60 FPS cap + DLSS + native DLSS Frame Generation 2x + Reflex):
        Balanced  -> DLSS Quality          (~1706x960 -> 2560x1440)
        MaxFPS    -> DLSS Balanced         (~1500x844 -> 2560x1440)
        Quality   -> DLSS Ultra Quality    (~1971x1109 -> 2560x1440)

    Sharpness: AMD RCAS sharpening after DLSS is set to 0.5 (VODKA default 0.2;
    free for performance) and motion blur is turned off (sharper camera motion).
    Depth of field and heat haze are turned off too: the background stays in
    focus and distant detail is not distorted by heat shimmer, and the passes
    are skipped (no FPS cost; `-KeepDepthOfField` / `-KeepHeatHaze` restore).

    Texture detail is left at default (full quality).

    The existing file is backed up first; unknown lines, comments and other
    keys are preserved. Missing keys are inserted at the end of [picture].

    Default path resolution:
      1. -SettingsPath
      2. %LARP_DATA_DIR%\7952987A\settings.ini  (if the variable is set)
      3. <vodka>\data\7952987A\settings.ini      (portable layout, used here)
      4. %LOCALAPPDATA%\larp\data\7952987A\settings.ini
    Without an existing settings.ini use -Create.

.PARAMETER Profile
    Balanced (default), MaxFPS or Quality.

.PARAMETER SettingsPath
    Explicit path to settings.ini.

.PARAMETER Create
    Create settings.ini (and its folder) when it does not exist yet.

.PARAMETER EnableRayReconstruction
    Also write ray_reconstruction = on (use DLSS Ray Reconstruction, needs
    dlss\nvngx_dlssd.dll and Hardware Ray Tracing enabled). Without the switch
    the key is written off: on this 8 GB card at 2560x1440 DLSS Quality RR
    overflows VRAM (advisor: est 7.25 > 6.85 GB, "VRAM FULL (6.6/6.8 GB) -
    lower Texture detail or RR", ~24 fps vs ~30-33 without it).

.PARAMETER Sharpening
    AMD RCAS sharpening strength after DLSS, 0 (off) to 1. Default 0.5
    (VODKA's own default is 0.2). 0.6-0.7 looks crisper, 0.4 is subtler.

.PARAMETER KeepMotionBlur
    Leave motion_blur at default instead of turning it off (off = sharper
    camera motion and a bit faster).

.PARAMETER KeepDepthOfField
    Leave depth_of_field at default (on) instead of turning it off.

.PARAMETER KeepHeatHaze
    Leave heat_haze at default (on) instead of turning it off.

.PARAMETER Show
    Only print the profile key table, do not touch any file.

.EXAMPLE
    .\Set-VodkaProfile.ps1 -Profile Balanced -Create
    .\Set-VodkaProfile.ps1 -Profile MaxFPS
    .\Set-VodkaProfile.ps1 -Profile Quality -Sharpening 0.5
    .\Set-VodkaProfile.ps1 -Profile Balanced -KeepMotionBlur
#>
[CmdletBinding()]
param(
    [ValidateSet('Balanced', 'MaxFPS', 'Quality')]
    [string]$Profile = 'Balanced',
    [string]$SettingsPath,
    [switch]$Create,
    [switch]$EnableRayReconstruction,
    [ValidateRange(0, 1)]
    [double]$Sharpening = 0.5,
    [switch]$KeepMotionBlur,
    [switch]$KeepDepthOfField,
    [switch]$KeepHeatHaze,
    [switch]$Show
)

$ErrorActionPreference = 'Stop'
$VodkaDir = Split-Path -Parent $PSScriptRoot
$TitleId = '7952987A'

$profiles = @{
    Balanced = [ordered]@{
        frame_rate        = '60'
        upscaler          = 'dlss'
        upscaler_mode     = 'quality'
        frame_generator   = 'dlss'
        frame_generation  = '2x'
        reflex            = 'on'
    }
    MaxFPS = [ordered]@{
        frame_rate        = '60'
        upscaler          = 'dlss'
        upscaler_mode     = 'balanced'
        frame_generator   = 'dlss'
        frame_generation  = '2x'
        reflex            = 'on'
    }
    Quality = [ordered]@{
        frame_rate        = '60'
        upscaler          = 'dlss'
        upscaler_mode     = 'ultra quality'
        frame_generator   = 'dlss'
        frame_generation  = '2x'
        reflex            = 'on'
    }
}

$map = [ordered]@{}
foreach ($k in $profiles[$Profile].Keys) { $map[$k] = $profiles[$Profile][$k] }
if ($EnableRayReconstruction) { $map['ray_reconstruction'] = 'on' } else { $map['ray_reconstruction'] = 'off' }
if ($Sharpening -gt 0) {
    $map['upscaler_sharpening'] = $Sharpening.ToString('0.0#', [Globalization.CultureInfo]::InvariantCulture)
} else {
    $map['upscaler_sharpening'] = 'off'
}
if ($KeepMotionBlur) { $map['motion_blur'] = 'default' } else { $map['motion_blur'] = 'off' }
if ($KeepDepthOfField) { $map['depth_of_field'] = 'default' } else { $map['depth_of_field'] = 'off' }
if ($KeepHeatHaze) { $map['heat_haze'] = 'default' } else { $map['heat_haze'] = 'off' }

if ($Show) {
    Write-Host ("Profile {0}:" -f $Profile)
    foreach ($k in $map.Keys) { Write-Host ("  {0} = {1}" -f $k, $map[$k]) }
    return
}

function Resolve-SettingsPath {
    param([string]$Explicit)
    if ($Explicit) { return $Explicit }
    $portableRoot = Join-Path $VodkaDir 'data'
    if ($env:LARP_DATA_DIR) { return (Join-Path $env:LARP_DATA_DIR "$TitleId\settings.ini") }
    if (Test-Path -LiteralPath $portableRoot) { return (Join-Path $portableRoot "$TitleId\settings.ini") }
    $roamRoot = Join-Path $env:LOCALAPPDATA 'larp\data'
    foreach ($c in @((Join-Path $roamRoot "$TitleId\settings.ini"), (Join-Path $roamRoot 'settings.ini'))) {
        if (Test-Path -LiteralPath $c) { return $c }
    }
    return (Join-Path $portableRoot "$TitleId\settings.ini")
}

$target = Resolve-SettingsPath -Explicit $SettingsPath
$backup = $null
$lines = New-Object System.Collections.Generic.List[string]
if (Test-Path -LiteralPath $target) {
    $backup = "{0}.bak-{1}" -f $target, (Get-Date -Format 'yyyyMMdd-HHmmss')
    Copy-Item -LiteralPath $target -Destination $backup -Force
    foreach ($line in [IO.File]::ReadAllLines($target)) { $lines.Add($line) }
} else {
    if (-not $Create) {
        Write-Host "settings.ini not found: $target" -ForegroundColor Yellow
        Write-Host 'Launch the game through Play-Vodka.ps1 once so VODKA writes it,' -ForegroundColor Yellow
        Write-Host 'or re-run this script with -Create to pre-create it.' -ForegroundColor Yellow
        exit 1
    }
    $dir = Split-Path -Parent $target
    if (-not (Test-Path -LiteralPath $dir)) { New-Item -Path $dir -ItemType Directory -Force | Out-Null }
    $lines.Add('[picture]')
}

$rx = [regex]'^(\s*)([A-Za-z0-9_]+)(\s*)=\s*(.*)$'
$seen = @{}
for ($i = 0; $i -lt $lines.Count; $i++) {
    $m = $rx.Match($lines[$i])
    if (-not $m.Success) { continue }
    $key = $m.Groups[2].Value.ToLowerInvariant()
    if ($map.Contains($key) -and -not $seen.ContainsKey($key)) {
        $lines[$i] = "{0} = {1}" -f $key, $map[$key]
        $seen[$key] = $true
    }
}

$missing = @()
foreach ($k in $map.Keys) { if (-not $seen.ContainsKey($k)) { $missing += $k } }
if ($missing.Count -gt 0) {
    $insertAt = $lines.Count
    $picStart = -1
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if ($lines[$i].Trim() -match '^\[picture\]$') { $picStart = $i; break }
    }
    if ($picStart -ge 0) {
        $insertAt = $lines.Count
        for ($i = $picStart + 1; $i -lt $lines.Count; $i++) {
            if ($lines[$i].Trim() -match '^\[.+\]$') { $insertAt = $i; break }
        }
        while ($insertAt -gt $picStart + 1 -and $lines[$insertAt - 1].Trim() -eq '') { $insertAt-- }
    } elseif ($lines.Count -gt 0 -and $lines[$lines.Count - 1].Trim() -ne '') {
        $lines.Add('')
        $lines.Add('[picture]')
        $insertAt = $lines.Count
    }
    $newLines = @()
    foreach ($k in $missing) { $newLines += ("{0} = {1}" -f $k, $map[$k]) }
    $lines.InsertRange($insertAt, [string[]]$newLines)
}

$enc = New-Object System.Text.UTF8Encoding($false)
[IO.File]::WriteAllLines($target, $lines.ToArray(), $enc)

Write-Host ("Profile {0} written to {1}" -f $Profile, $target) -ForegroundColor Green
foreach ($k in $map.Keys) { Write-Host ("  {0} = {1}" -f $k, $map[$k]) }
if ($backup) { Write-Host ("Backup: {0}" -f $backup) }
Write-Host ''
Write-Host 'Note: frame generation needs the MFG-Unlocker + Streamline runtimes' -ForegroundColor Cyan
Write-Host '(mfg\MFGUnlocker.dll and streamline\ beside vodka.exe). If DLSS FG is unavailable, set frame_generator = fsr' -ForegroundColor Cyan
Write-Host 'after installing FSR with scripts\get-runtimes.ps1 -Components FSR.' -ForegroundColor Cyan
