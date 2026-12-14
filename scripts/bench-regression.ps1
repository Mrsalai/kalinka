#requires -Version 5.1

<#
.SYNOPSIS
Compares baseline and candidate VODKA session logs and fails on a frame-rate or hitch regression.
.DESCRIPTION
Runs scripts\bench_parse.py over two sets of session logs (files, or folders of *.log and
*.txt files) and writes report.json and report.html into -OutDir. Each log should hold one
session of the same route (for example the same save, the same drive through the city).
Several sessions per side are pooled; use two or more per side, as one hitch can decide a
single session's 1% low.

The gates (defaults: median FPS drop over 2%, 1% low drop over 5%, more >65 ms hitches
than the baseline after scaling to its length) make the script exit 1. Pass -ReportOnly to
always exit 0 when the reports were written.

The script never starts the game. Record the sessions first; see docs\performance-benchmarks.md.
.PARAMETER Baseline
Log files or folders of the baseline build.
.PARAMETER Candidate
Log files or folders of the candidate build.
.PARAMETER OutDir
Folder for report.json and report.html. Defaults to target\bench-reports\<yyyyMMdd-HHmmss> in the checkout (ignored by Git).
.PARAMETER SkipSeconds
Presented time to drop at the start of every session (loading and shader warm-up).
.PARAMETER StartAfter
Regular expression: measure each session only after its first matching log line.
.PARAMETER HitchThresholdMs
LARP_HITCH_MS the sessions ran with (default 65). Hitch buckets at or above it are exact counts.
.PARAMETER MaxFpsDropPct
Median FPS gate, percent (default 2).
.PARAMETER MaxLowDropPct
1% low FPS gate, percent (default 5).
.PARAMETER MaxHitchIncrease
Allowed rise in >65 ms hitches (default 0).
.PARAMETER MaxP99IncreasePct
Optional gate on the p99 frame time, percent.
.PARAMETER ReportOnly
Write the reports but exit 0 even when a gate fails.
.PARAMETER Python
Python 3.10+ to use. Defaults to python on PATH, then the py launcher.
.PARAMETER DryRun
Check the inputs and print the command without running the comparison or writing files.
.EXAMPLE
.\scripts\bench-regression.ps1 -Baseline logs\main -Candidate logs\branch -SkipSeconds 60
.EXAMPLE
.\scripts\bench-regression.ps1 -Baseline a1.log,a2.log -Candidate b1.log,b2.log -ReportOnly -DryRun
#>
[CmdletBinding()]
param(
    [string[]]$Baseline,
    [string[]]$Candidate,
    [string]$OutDir,
    [double]$SkipSeconds = 0,
    [string]$StartAfter,
    [double]$HitchThresholdMs = 65,
    [double]$MaxFpsDropPct = 2,
    [double]$MaxLowDropPct = 5,
    [double]$MaxHitchIncrease = 0,
    [Nullable[double]]$MaxP99IncreasePct,
    [string]$BaselineLabel = 'baseline',
    [string]$CandidateLabel = 'candidate',
    [switch]$ReportOnly,
    [string]$Python,
    [switch]$DryRun,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
if ($Help -or -not $Baseline -or -not $Candidate) {
    Get-Help $PSCommandPath -Detailed
    if ($Help) { return }
    throw 'Pass -Baseline and -Candidate (log files or folders).'
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$parser = Join-Path $PSScriptRoot 'bench_parse.py'
if (-not (Test-Path -LiteralPath $parser -PathType Leaf)) { throw "Missing '$parser'." }

# The session logs of one side: files as given, folders by their *.log and *.txt files.
function Resolve-Logs([string]$Side, [string[]]$Paths) {
    $files = New-Object System.Collections.Generic.List[string]
    foreach ($path in $Paths) {
        $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path)
        if (Test-Path -LiteralPath $full -PathType Container) {
            $found = @(Get-ChildItem -LiteralPath $full -File |
                Where-Object { $_.Extension -in '.log', '.txt' } | Sort-Object Name)
            if (-not $found) { throw "$Side folder '$full' has no .log or .txt files." }
            foreach ($file in $found) { $files.Add($file.FullName) }
        } elseif (Test-Path -LiteralPath $full -PathType Leaf) {
            $files.Add($full)
        } else {
            throw "$Side log '$full' does not exist."
        }
    }
    , $files.ToArray()
}

# Python 3.10+, as the parser needs.
function Find-Python {
    $candidates = New-Object System.Collections.Generic.List[object]
    if ($Python) {
        $candidates.Add(@($Python))
    } else {
        $python = Get-Command python -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($python) { $candidates.Add(@($python.Source)) }
        $py = Get-Command py -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($py) { $candidates.Add(@($py.Source, '-3')) }
    }
    foreach ($candidate in $candidates) {
        $prefix = @($candidate | Select-Object -Skip 1)
        $global:LASTEXITCODE = $null
        try {
            & $candidate[0] @prefix -B -c 'import sys; sys.exit(sys.version_info < (3, 10))' 2>$null | Out-Null
        } catch {
            continue
        }
        if ($global:LASTEXITCODE -eq 0) { return , $candidate }
    }
    throw 'Python 3.10+ was not found. Install it, put python on PATH, or pass -Python.'
}

$baselineLogs = Resolve-Logs 'Baseline' $Baseline
$candidateLogs = Resolve-Logs 'Candidate' $Candidate
$shared = @($baselineLogs | Where-Object { $candidateLogs -contains $_ })
if ($shared) { throw "The same log is on both sides: $($shared -join ', ')." }
if ($SkipSeconds -lt 0) { throw '-SkipSeconds must not be negative.' }

if (-not $OutDir) {
    $OutDir = Join-Path $repo ('target\bench-reports\' + (Get-Date).ToString('yyyyMMdd-HHmmss'))
}
$OutDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)
$json = Join-Path $OutDir 'report.json'
$html = Join-Path $OutDir 'report.html'

$arguments = New-Object System.Collections.Generic.List[string]
$arguments.Add('-B')
$arguments.Add($parser)
$arguments.Add('--baseline')
foreach ($log in $baselineLogs) { $arguments.Add($log) }
$arguments.Add('--candidate')
foreach ($log in $candidateLogs) { $arguments.Add($log) }
foreach ($pair in @(
    @('--baseline-label', $BaselineLabel),
    @('--candidate-label', $CandidateLabel),
    @('--json', $json),
    @('--html', $html),
    @('--skip-seconds', $SkipSeconds.ToString([Globalization.CultureInfo]::InvariantCulture)),
    @('--hitch-threshold-ms', $HitchThresholdMs.ToString([Globalization.CultureInfo]::InvariantCulture)),
    @('--max-fps-drop-pct', $MaxFpsDropPct.ToString([Globalization.CultureInfo]::InvariantCulture)),
    @('--max-low-drop-pct', $MaxLowDropPct.ToString([Globalization.CultureInfo]::InvariantCulture)),
    @('--max-hitch-increase', $MaxHitchIncrease.ToString([Globalization.CultureInfo]::InvariantCulture))
)) {
    $arguments.Add($pair[0])
    $arguments.Add($pair[1])
}
if ($null -ne $MaxP99IncreasePct) {
    $arguments.Add('--max-p99-increase-pct')
    $arguments.Add(([double]$MaxP99IncreasePct).ToString([Globalization.CultureInfo]::InvariantCulture))
}
if ($StartAfter) {
    $arguments.Add('--start-after')
    $arguments.Add($StartAfter)
}
if (-not $ReportOnly) { $arguments.Add('--fail-on-regression') }

Write-Host "Baseline ($BaselineLabel): $($baselineLogs.Count) log(s)"
foreach ($log in $baselineLogs) { Write-Host "  $log" }
Write-Host "Candidate ($CandidateLabel): $($candidateLogs.Count) log(s)"
foreach ($log in $candidateLogs) { Write-Host "  $log" }
if ($baselineLogs.Count -lt 2 -or $candidateLogs.Count -lt 2) {
    Write-Warning 'Fewer than two sessions on a side: one hitch can decide its 1% low. Record two or more per side.'
}

if ($DryRun) {
    $pythonText = try { (Find-Python) -join ' ' } catch { "<not found: $($_.Exception.Message)>" }
    $quoted = $arguments | ForEach-Object { if ($_ -match '\s') { '"' + $_ + '"' } else { $_ } }
    Write-Host "Dry run: would write $json and $html"
    Write-Host "Dry run: $pythonText $($quoted -join ' ')"
    return
}

$pythonCommand = Find-Python
$pythonPrefix = @($pythonCommand | Select-Object -Skip 1)
New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$preference = $ErrorActionPreference
$ErrorActionPreference = 'Continue'
try {
    $global:LASTEXITCODE = $null
    & $pythonCommand[0] @pythonPrefix @arguments
    $code = $global:LASTEXITCODE
} finally {
    $ErrorActionPreference = $preference
}
if ($null -eq $code) { throw 'bench_parse.py did not run.' }
if ($code -eq 2) { throw 'bench_parse.py refused the input (see the message above).' }
if ($code -ne 0 -and $code -ne 1) { throw "bench_parse.py failed with exit code $code." }
Write-Host "Reports: $html"
Write-Host "         $json"
if ($code -eq 1) {
    Write-Host 'Regression: at least one gate failed.' -ForegroundColor Red
    exit 1
}
