#requires -Version 5.1
<#
.SYNOPSIS
Record a running Tracy build of VODKA and rank CPU, GPU and shader work.
.DESCRIPTION
Start a build made with --profile tracy --features tracy, with LARP_CARD_TIMES=1
in the game's environment. Reach the scene, start this script in a second
console, then return to the game. Keep the same route for comparison runs.
Use Tracy's matching capture and csvexport tools (tested with 0.14.1).
Pass -LauncherLog if the game's output is redirected to another log.

Use -ResourceReport with LARP_RESOURCE_REPORT_FRAMES=300 to include the
working set, stalls and translator counters. The JSON summary uses Python 3.

Each run writes a new folder. For live runs only timing lines appended during
capture are saved. -TraceFile reprocesses an existing capture, -AnalysisDir
reads raw cpu.psv, gpu.psv and optional plots.psv files without Tracy.
Use -PlotsFile to pair an earlier export with plots from the same trace.
In either offline mode
the log defaults to timings.log next to the input. An explicit offline log
should contain just that run. Trace and log files can contain local paths.
.EXAMPLE
.\scripts\capture-profile.ps1 -Label city-day -Seconds 45
.EXAMPLE
.\scripts\capture-profile.ps1 -TraceFile .\recording.tracy -LauncherLog .\timings.log
#>
[CmdletBinding(DefaultParameterSetName = 'Record')]
param(
    [Parameter(ParameterSetName = 'Record')]
    [ValidateRange(1, 600)][int]$Seconds = 45,
    [Parameter(ParameterSetName = 'Record')]
    [ValidateRange(0, 60)][int]$DelaySeconds = 5,
    [Parameter(ParameterSetName = 'Record')]
    [ValidateRange(1, 65535)][int]$Port = 8086,
    [Parameter(ParameterSetName = 'Trace', Mandatory)][string]$TraceFile,
    [Parameter(ParameterSetName = 'Analysis', Mandatory)][string]$AnalysisDir,
    [Parameter(ParameterSetName = 'Analysis')][string]$PlotsFile,
    [ValidatePattern('^[a-zA-Z0-9_-]{1,40}$')][string]$Label = 'city',
    [ValidateRange(1, 50)][int]$Top = 15,
    [string]$TracyDir,
    [string]$LauncherLog,
    [switch]$ResourceReport,
    [string]$OutputRoot
)

$ErrorActionPreference = 'Stop'
$csvOptions = @{ Encoding = 'UTF8' }
if ($PSVersionTable.PSVersion.Major -lt 6) { $csvOptions.NoTypeInformation = $true }
$mode = $PSCmdlet.ParameterSetName
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$parent = Split-Path -Parent $repo
$portable = Test-Path -LiteralPath (Join-Path $parent 'bin\vodka.exe')
$base = if ($portable) { $parent } else { $repo }
if (!$TracyDir) { $TracyDir = Join-Path $base 'profiling\tracy' }
if (!$OutputRoot) {
    $OutputRoot = if ($portable) { Join-Path $base 'profiling' } else { Join-Path $repo 'target\profiling' }
}
if ($mode -ne 'Analysis') {
    $export = (Get-Item -LiteralPath (Join-Path $TracyDir 'tracy-csvexport.exe')).FullName
}
if ($mode -eq 'Record') {
    $capture = (Get-Item -LiteralPath (Join-Path $TracyDir 'tracy-capture.exe')).FullName
    $listeners = [Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties().GetActiveTcpListeners()
    if (!($listeners | Where-Object { $_.Port -eq $Port })) {
        throw "No Tracy listener on port $Port. Start the profiling build first, then reach the test scene."
    }
    if (!$LauncherLog) {
        $LauncherLog = if ($portable) { Join-Path $base 'bin\logs\launcher.log' } else { Join-Path $base 'logs\launcher.log' }
    }
} else {
    if ($mode -eq 'Trace') {
        $TraceFile = (Get-Item -LiteralPath $TraceFile).FullName
        $source = Split-Path -Parent $TraceFile
    } else {
        $source = (Get-Item -LiteralPath $AnalysisDir).FullName
    }
    if (!$LauncherLog) { $LauncherLog = Join-Path $source 'timings.log' }
}

$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
$out = (New-Item -ItemType Directory -Path (Join-Path $OutputRoot "$stamp-$Label")).FullName
Write-Host "Profile folder: $out"
$offset = 0L
if ($mode -eq 'Record') {
    $TraceFile = Join-Path $out 'capture.tracy'
    if ($DelaySeconds) {
        Write-Host "Switch back to the game. Recording starts in $DelaySeconds seconds."
        Start-Sleep -Seconds $DelaySeconds
    }
    if (Test-Path -LiteralPath $LauncherLog -PathType Leaf) {
        $offset = (Get-Item -LiteralPath $LauncherLog).Length
    }
    Write-Host "Recording for $Seconds seconds."
    & $capture -a 127.0.0.1 -p $Port -s $Seconds -o $TraceFile
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $TraceFile -PathType Leaf)) {
        throw 'Tracy capture failed. Check tool versions and close any other connected profiler.'
    }
}

# Take the log snapshot before CSV export, which can take several minutes.
$timings = Join-Path $out 'timings.log'
if (Test-Path -LiteralPath $LauncherLog -PathType Leaf) {
    $logPath = (Get-Item -LiteralPath $LauncherLog).FullName
    $file = [IO.File]::Open($logPath, 'Open', 'Read', 'ReadWrite, Delete')
    $reader = [IO.StreamReader]::new($file)
    try {
        # Detect the encoding even if a Windows PowerShell redirect used UTF-16.
        [void]$reader.Peek()
        $reader.DiscardBufferedData()
        $end = $file.Length
        if ($offset -gt $end) { $offset = 0 }
        [void]$file.Seek($offset, 'Begin')
        $writer = [IO.StreamWriter]::new($timings)
        try {
            while (($line = $reader.ReadLine()) -ne $null) {
                if ($line -match "fps, [\d.]+ ms/frame|the card's time by what ran \(LARP_CARD_TIMES\)" -or
                    ($ResourceReport -and $line -match 'resource working set|resource top 50|card memory summary|texture inventory|BC texture mappings|heapfeed writer waits|redundant work skipped|list translation frame=|retiring idle read-only card mirrors|stall on draw/dispatch|times between presents over|the title''s frame in the layer')) {
                    $writer.WriteLine($line)
                }
            }
        } finally { $writer.Dispose() }
    } finally { $reader.Dispose() }
}

function Export-TracyData([string]$Kind, [string]$Options) {
    Write-Host "Exporting $Kind data..."
    # Copy stdout as bytes. Windows PowerShell's line-by-line redirection
    # spends most of the export handling millions of individual GPU events.
    $process = [Diagnostics.Process]::new()
    $process.StartInfo.FileName = $export
    $process.StartInfo.Arguments = $Options + ' -s "|" "' + $TraceFile + '"'
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.CreateNoWindow = $true
    $process.StartInfo.RedirectStandardOutput = $true
    $stream = [IO.File]::Open((Join-Path $out "$Kind.psv"), 'CreateNew', 'Write')
    try {
        if (!$process.Start()) { throw "Could not start $export." }
        $process.StandardOutput.BaseStream.CopyTo($stream)
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "Tracy $Kind export failed. Retained $TraceFile." }
    } finally {
        $stream.Dispose()
        $process.Dispose()
    }
}

if ($mode -ne 'Analysis') {
    $source = $out
    Export-TracyData 'cpu' '-e'
    # The filter suppresses CPU event rows while -p still exports all plots.
    Export-TracyData 'plots' '-u -p -f __vodka_plots_only__'
    Export-TracyData 'gpu' '-g'
}

# Keep the hot loop in .NET on both Windows PowerShell and PowerShell 7.
# The export has one line per GPU event. Store only one counter per name.
if (!('Vodka.TracyZones' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;

namespace Vodka {
    public static class TracyZones {
        public static Dictionary<string, long[]> Read(string path, bool cpu) {
            var zones = new Dictionary<string, long[]>(StringComparer.Ordinal);
            using (var reader = File.OpenText(path)) {
                var header = reader.ReadLine();
                var expected = cpu
                    ? "name|src_file|src_line|total_ns|total_perc|counts|mean_ns|min_ns|max_ns|"
                    : "name|src_file|Time from start of program|GPU execution time";
                if (header == null || !header.StartsWith(expected, StringComparison.Ordinal))
                    throw new InvalidDataException("Unexpected Tracy header in " + path);
                int columns = header.Split('|').Length;
                string line;
                while ((line = reader.ReadLine()) != null) {
                    if (line.Length == 0) continue;
                    // csvexport doesn't quote separators in zone names.
                    var fields = line.Split('|');
                    int extra = fields.Length - columns;
                    if (extra < 0) throw new InvalidDataException("Incomplete Tracy row in " + path);
                    var name = extra == 0 ? fields[0] : string.Join("|", fields, 0, extra + 1);
                    long duration = long.Parse(fields[extra + 3], CultureInfo.InvariantCulture);
                    long count = cpu ? long.Parse(fields[extra + 5], CultureInfo.InvariantCulture) : 1;
                    long max = cpu ? long.Parse(fields[extra + 8], CultureInfo.InvariantCulture) : duration;
                    long[] z;
                    if (!zones.TryGetValue(name, out z)) zones.Add(name, z = new long[3]);
                    z[0] += duration;
                    z[1] += count;
                    z[2] = Math.Max(z[2], max);
                }
            }
            return zones;
        }
    }
}
'@
}

function Read-TracyZones([string]$Kind) {
    $path = Join-Path $source "$Kind.psv"
    $totals = [Vodka.TracyZones]::Read($path, ($Kind -eq 'cpu'))
    foreach ($name in $totals.Keys) {
        $zone = $totals[$name]
        [pscustomobject]@{
            Zone = $name
            Calls = $zone[1]
            TotalMs = $zone[0] / 1e6
            PeakMs = $zone[2] / 1e6
            MsPerFrame = if ($frameCount) { $zone[0] / 1e6 / $frameCount }
        }
    }
}

function Get-Percentile([double[]]$Sorted, [double]$Fraction) {
    $rank = ($Sorted.Length - 1) * $Fraction
    $lower = [int][Math]::Floor($rank)
    $upper = [int][Math]::Ceiling($rank)
    $Sorted[$lower] + ($rank - $lower) * ($Sorted[$upper] - $Sorted[$lower])
}

$report = [Collections.Generic.List[string]]::new()
$report.Add("VODKA - $Label")
$report.Add('CPU self time includes waits. GPU zones can nest and queues overlap. Do not add these times.')
$frameCount = 0
$plotPath = if ($PlotsFile) { (Get-Item -LiteralPath $PlotsFile).FullName } else { Join-Path $source 'plots.psv' }
if (Test-Path -LiteralPath $plotPath -PathType Leaf) {
    # "Frame" is a separate plot. Only "frame ms" tracks VODKA's base frames.
    $frameRows = @(foreach ($line in [IO.File]::ReadLines($plotPath)) {
        if (!$line.StartsWith('frame ms|', [StringComparison]::Ordinal)) { continue }
        $fields = $line.Split('|')
        if ($fields.Length -ne 7) { throw "Invalid frame plot row in $plotPath." }
        [pscustomobject]@{ TimestampNs = [long]$fields[3]; FrameMs = [double]$fields[6] }
    })
    $frameCount = $frameRows.Count
    if ($frameCount) {
        $frameRows | Export-Csv -LiteralPath (Join-Path $out 'frames.csv') @csvOptions
        [double[]]$durations = $frameRows.FrameMs
        [Array]::Sort($durations)
        $total = ($durations | Measure-Object -Sum).Sum
        if ($total -le 0) { throw 'Frame timings have no elapsed time.' }
        $report.Add(('{0} base frames in {1:F2} s, {2:F2} FPS before frame generation.' -f $frameCount, ($total / 1000), (1000 * $frameCount / $total)))
        $report.Add(('Frame time (ms)  mean {0:F2}  p50 {1:F2}  p95 {2:F2}  p99 {3:F2}  peak {4:F2}' -f ($total / $frameCount), (Get-Percentile $durations 0.50), (Get-Percentile $durations 0.95), (Get-Percentile $durations 0.99), $durations[-1]))
    }
}
foreach ($kind in 'cpu', 'gpu') {
    Write-Host "Ranking $kind zones..."
    $zones = @(Read-TracyZones $kind | Sort-Object TotalMs -Descending)
    $report.Add("")
    $report.Add("$($kind.ToUpperInvariant()) zones by total milliseconds")
    if (!$zones.Count) {
        $report.Add("No $kind zones recorded.")
        continue
    }
    $zones | Export-Csv -LiteralPath (Join-Path $out "$kind.csv") @csvOptions
    foreach ($zone in ($zones | Select-Object -First $Top)) {
        $report.Add(('{0,10:F2} ms  {1,8} calls  {2}' -f $zone.TotalMs, $zone.Calls, $zone.Zone))
    }
    foreach ($zone in ($zones | Where-Object { $_.Zone -match 'ray[- ]tracing.*build|[BT]LAS.*build|BVH.*build' })) {
        $report.Add(('BVH {0}  {1:F2} ms total, {2:F3} ms peak  {3}' -f $kind, $zone.TotalMs, $zone.PeakMs, $zone.Zone))
    }
    if ($kind -eq 'gpu' -and $frameCount) {
        # Different mesh pipelines can end in the same pixel program. The
        # measurement covers the whole draw, not isolated pixel shader cost.
        $groups = @{}
        foreach ($zone in $zones) {
            if ($zone.Zone -match '^draws: (.+)$') {
                $stage = ($Matches[1] -split ' \+ ')[-1]
            } elseif ($zone.Zone -like 'compute *') {
                $stage = $zone.Zone
            } else { continue }
            $groups[$stage] += $zone.TotalMs
        }
        $byStage = foreach ($stage in $groups.Keys) {
            [pscustomobject]@{ LastStage = $stage; MsPerFrame = $groups[$stage] / $frameCount }
        }
        $byStage = @($byStage | Sort-Object MsPerFrame -Descending)
        if ($byStage.Count) {
            $byStage | Export-Csv -LiteralPath (Join-Path $out 'gpu-by-stage.csv') @csvOptions
            $report.Add('Draw and dispatch time grouped by last shader stage (ms per base frame)')
            foreach ($item in ($byStage | Select-Object -First $Top)) {
                $report.Add(('{0,8:F3}  {1}' -f $item.MsPerFrame, $item.LastStage))
            }
        }
    }
}

$frames = 0L
$samples = 0
$frameMs = $cpuMs = $graphicsMs = $computeMs = $missed = 0.0
$passes = @{}
$shaders = @{}
if (Test-Path -LiteralPath $timings) {
    foreach ($line in [IO.File]::ReadLines($timings)) {
        if ($line -match 'fps, ([\d.]+) ms/frame \(([\d.]+) ms preparing') {
            $frameMs += [double]$Matches[1]
            $cpuMs += [double]$Matches[2]
            $samples++
        }
        if ($line -notmatch 'per frame over (\d+) frames: graphics queue ([\d.]+) ms in \d+ kinds, compute queue ([\d.]+) ms in \d+ kinds, ([\d.]+) marks not taken') { continue }
        $n = [long]$Matches[1]
        $frames += $n
        $graphicsMs += $n * [double]$Matches[2]
        $computeMs += $n * [double]$Matches[3]
        $missed += $n * [double]$Matches[4]
        if ($line -match 'longest stretch in ms\): (.*?); the draws of all pipelines .*? as ms a frame: (.*)$') {
            $stages = $Matches[2]
            foreach ($entry in ($Matches[1] -split '; ')) {
                if ($entry -notlike 'between lists*' -and $entry -match '^(.+) ([\d.]+) \([\d.]+, [\d.]+\)$') {
                    $passes[$Matches[1]] += $n * [double]$Matches[2]
                }
            }
            foreach ($entry in ($stages -split '; ')) {
                if ($entry -match '^(.+) ([\d.]+)$') { $shaders[$Matches[1]] += $n * [double]$Matches[2] }
            }
        }
    }
}
$report.Add("")
if ($samples) {
    $report.Add(('VODKA averages over {0} samples: frame {1:F2} ms, CPU preparation {2:F2} ms.' -f $samples, ($frameMs / $samples), ($cpuMs / $samples)))
}
if ($frames) {
    $report.Add('Log intervals can extend beyond the trace boundaries.')
    $report.Add(('Queue timings over {0} frames: graphics {1:F2} ms/frame, compute {2:F2} ms/frame.' -f $frames, ($graphicsMs / $frames), ($computeMs / $frames)))
    $report.Add(('Dropped marks per frame: {0:F2}. Only the heaviest entries in each log interval are available.' -f ($missed / $frames)))
    foreach ($kind in 'passes', 'shaders') {
        $table = if ($kind -eq 'passes') { $passes } else { $shaders }
        $ranking = foreach ($name in $table.Keys) {
            [pscustomobject]@{ Name = $name; ReportedMsPerFrame = $table[$name] / $frames }
        }
        $ranking = @($ranking | Sort-Object ReportedMsPerFrame -Descending)
        if (!$ranking.Count) { continue }
        $ranking | Export-Csv -LiteralPath (Join-Path $out "$kind.csv") @csvOptions
        $report.Add("$kind by reported milliseconds per frame")
        foreach ($item in ($ranking | Select-Object -First $Top)) {
            $report.Add(('{0,8:F3}  {1}' -f $item.ReportedMsPerFrame, $item.Name))
        }
    }
} else {
    $report.Add('No card reports. Set LARP_CARD_TIMES=1 before launching VODKA and check -LauncherLog.')
}
$report | Set-Content -LiteralPath (Join-Path $out 'summary.txt') -Encoding UTF8
$report | Write-Host
if ($ResourceReport) {
    $python = Get-Command 'python.exe' -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (!$python -or !(Test-Path -LiteralPath $timings -PathType Leaf)) {
        Write-Warning 'The JSON report needs Python 3 and a readable launcher log. The trace is still available.'
    } else {
        $options = @()
        if (Test-Path -LiteralPath $plotPath -PathType Leaf) { $options = @('--plots', $plotPath) }
        $json = & $python.Source -X utf8 (Join-Path $PSScriptRoot 'tech-report.py') $timings @options
        if ($LASTEXITCODE -eq 0) {
            $json | Set-Content -LiteralPath (Join-Path $out 'resources.json') -Encoding UTF8
        } else {
            Write-Warning 'Resource analysis failed. The original timing log and trace are still available.'
        }
    }
}
Write-Host "Saved profile to $out"
