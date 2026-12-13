#requires -Version 5.1
# Test offline analysis with synthetic Tracy exports and two unequal log windows.
param([string]$ScratchRoot = (Join-Path $PSScriptRoot '..\..\target'))

$ErrorActionPreference = 'Stop'
$root = [IO.Path]::GetFullPath($ScratchRoot)
$fixture = Join-Path $root ('profile-fixture-' + [guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($fixture)
try {
    @'
name|src_file|src_line|total_ns|total_perc|counts|mean_ns|min_ns|max_ns|std_ns
submit, host|host.rs|10|3000000|20|2|1500000|1000000|2000000|0.0
submit, host|host.rs|20|4000000|10|1|4000000|4000000|4000000|0.0
'@ | Set-Content -LiteralPath (Join-Path $fixture 'cpu.psv') -Encoding ASCII
    @'
name|src_file|Time from start of program|GPU execution time
draw A|B||10000|100000
layer: ray-tracing structure builds||20000|300000
layer: ray-tracing structure builds||30000|400000
draws: mesh aa + pixel 121||35000|25000
draws: mesh bb + pixel 121||45000|55000
'@ | Set-Content -LiteralPath (Join-Path $fixture 'gpu.psv') -Encoding ASCII
    @'
name|src_file|src_line|ns_since_start|exec_time_ns|thread|value
Frame|||8000|||99.000
frame ms|||10000|||10.000
frame ms|||20000|||20.000
frame ms|||30000|||40.000
frame ms|||40000|||30.000
'@ | Set-Content -LiteralPath (Join-Path $fixture 'plots.psv') -Encoding ASCII
    $log = Join-Path $fixture 'timings.log'
    'unrelated text' | Set-Content -LiteralPath $log -Encoding ASCII
    foreach ($n in 100, 300) {
        $ms = if ($n -eq 100) { '2.100' } else { '1.300' }
        $line = "the card's time by what ran (LARP_CARD_TIMES), per frame over $n frames: graphics queue 12.30 ms in 123 kinds, compute queue 1.20 ms in 34 kinds, 0.0 marks not taken (list full); the heaviest as ms a frame (stretches a frame, the longest stretch in ms): between lists 11.222 (151.0, 0.250); draws: vertex aa + pixel 121 $ms (1.2, 2.400); the draws of all pipelines by their last stage's program (the pixel program where there is one), the heaviest thirty of 200 as ms a frame: pixel 121 $ms"
        Add-Content -LiteralPath $log -Value $line -Encoding ASCII
    }
    $output = Join-Path $fixture 'summary folder'
    & (Join-Path $PSScriptRoot '..\capture-profile.ps1') -AnalysisDir $fixture -OutputRoot $output
    $dir = (Get-ChildItem -LiteralPath $output -Directory).FullName
    $cpu = Import-Csv -LiteralPath (Join-Path $dir 'cpu.csv')
    $gpu = Import-Csv -LiteralPath (Join-Path $dir 'gpu.csv')
    if ($cpu.Zone -ne 'submit, host' -or $cpu.Calls -ne 3 -or $cpu.TotalMs -ne 7 -or $cpu.PeakMs -ne 4) {
        throw 'CPU zones were not grouped correctly.'
    }
    if ([double]$gpu[0].TotalMs -ne 0.7 -or [double]$gpu[0].PeakMs -ne 0.4 -or $gpu[1].Zone -ne 'draw A|B') {
        throw 'GPU event totals, peak or names are incorrect.'
    }
    $frames = @(Import-Csv -LiteralPath (Join-Path $dir 'frames.csv'))
    $summary = Get-Content -LiteralPath (Join-Path $dir 'summary.txt') -Raw
    if ($frames.Count -ne 4 -or $frames[2].FrameMs -ne 40 -or
        $summary -notmatch '40[.,]00 FPS' -or $summary -notmatch 'p95 38[.,]50') {
        throw 'Frame timings, rate or linear percentile are incorrect.'
    }
    $stages = @(Import-Csv -LiteralPath (Join-Path $dir 'gpu-by-stage.csv'))
    if ($stages.Count -ne 1 -or $stages[0].LastStage -ne 'pixel 121' -or [double]$stages[0].MsPerFrame -ne 0.02) {
        throw 'Draws sharing the last stage were not grouped correctly.'
    }
    foreach ($kind in 'passes', 'shaders') {
        $rows = @(Import-Csv -LiteralPath (Join-Path $dir "$kind.csv"))
        if ($rows.Count -ne 1 -or [double]$rows[0].ReportedMsPerFrame -ne 1.5) {
            throw "Incorrect weighting of $kind."
        }
    }
    if (Select-String -LiteralPath (Join-Path $dir 'timings.log') -Pattern 'unrelated') {
        throw 'Unrelated log messages should not be copied.'
    }
    # Exercise repeated invocation, missing plots and totals above 32 bits.
    $legacy = Join-Path $fixture 'legacy'
    [void][IO.Directory]::CreateDirectory($legacy)
    Copy-Item -LiteralPath (Join-Path $fixture 'cpu.psv') -Destination $legacy
    $writer = [IO.StreamWriter]::new((Join-Path $legacy 'gpu.psv'))
    try {
        $writer.WriteLine('name|src_file|Time from start of program|GPU execution time')
        for ($i = 0; $i -lt 4096; $i++) { $writer.WriteLine("compute ab||$i|1000000") }
    } finally { $writer.Dispose() }
    & (Join-Path $PSScriptRoot '..\capture-profile.ps1') -AnalysisDir $legacy -OutputRoot $legacy
    $legacyDir = (Get-ChildItem -LiteralPath $legacy -Directory).FullName
    $row = Import-Csv -LiteralPath (Join-Path $legacyDir 'gpu.csv')
    if ($row.Calls -ne 4096 -or [double]$row.TotalMs -ne 4096 -or $row.MsPerFrame) {
        throw 'Long GPU traces without plots should have exact totals and no per-frame cost.'
    }
} finally {
    $path = (Resolve-Path -LiteralPath $fixture).ProviderPath
    if ((Split-Path $path -Parent) -eq $root -and $path -eq $fixture) {
        Remove-Item -LiteralPath $path -Recurse -Force
    }
}
