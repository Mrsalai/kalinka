# Run with Windows PowerShell 5.1 (or 7) and Python 3.10+:
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\tests\test-build-pgo.ps1
# No Cargo build, no DXC, no LLVM and no game: build-pgo.ps1 runs as -DryRun, except Merge,
# which runs against a stand-in llvm-profdata.
$ErrorActionPreference = 'Stop'
$scripts = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$pgo = Join-Path $scripts 'build-pgo.ps1'
$bench = Join-Path $scripts 'bench-regression.ps1'
$temp = Join-Path ([IO.Path]::GetTempPath()) ('vodka-pgo-test-' + [guid]::NewGuid().ToString('N'))
$script:passed = 0

function Assert-True([bool]$Condition, [string]$Message) {
    if (-not $Condition) { throw "FAILED: $Message" }
    $script:passed++
}

function Assert-Match([string]$Text, [string]$Pattern, [string]$Message) {
    Assert-True ($Text -match $Pattern) "$Message (expected /$Pattern/ in:`n$Text)"
}

# Runs a script in this session; returns its output (all streams) as one string.
function Invoke-Script([string]$Path, [hashtable]$Arguments) {
    $global:LASTEXITCODE = 0
    (& $Path @Arguments *>&1 | Out-String -Width 4096)
}

# Runs a script with splatted arguments and expects it to throw.
function Assert-Throws([string]$Path, [hashtable]$Arguments, [string]$Pattern, [string]$Message) {
    try {
        & $Path @Arguments *>&1 | Out-Null
    } catch {
        Assert-Match $_.Exception.Message $Pattern $Message
        return
    }
    throw "FAILED: $Message (no error)"
}

$python = Get-Command python -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $python) { throw 'These tests need Python 3.10+ on PATH.' }

try {
    New-Item -ItemType Directory -Path $temp | Out-Null

    # --- Windows PowerShell 5.1 parser -------------------------------------------------
    foreach ($path in @($pgo, $bench, $PSCommandPath)) {
        $tokens = $null
        $errors = $null
        [void][System.Management.Automation.Language.Parser]::ParseFile($path, [ref]$tokens, [ref]$errors)
        Assert-True ($errors.Count -eq 0) "$path parses: $($errors | ForEach-Object { "$($_.Extent.StartLineNumber): $($_.Message)" })"
    }
    Write-Host "PowerShell $($PSVersionTable.PSVersion)"

    $profiles = Join-Path $temp 'profiles'
    $merged = Join-Path $temp 'out\vodka-merged.profdata'
    $instrumentTarget = Join-Path $temp 'instrument-target'
    $useTarget = Join-Path $temp 'use-target'
    $common = @{ ProfileDir = $profiles; MergedProfile = $merged; DryRun = $true }

    # --- Instrument -DryRun --------------------------------------------------------------
    $out = Invoke-Script $pgo ($common + @{ Stage = 'Instrument'; TargetDir = $instrumentTarget })
    Assert-Match $out 'CARGO_ENCODED_RUSTFLAGS = -Ctarget-cpu=x86-64-v3 -Cprofile-generate=' 'Instrument flags'
    Assert-Match $out ([regex]::Escape("-Cprofile-generate=$profiles")) 'Instrument writes into ProfileDir'
    Assert-Match $out 'CARGO_PROFILE_RELEASE_LTO = fat' 'Instrument uses fat LTO'
    Assert-Match $out 'CARGO_PROFILE_RELEASE_CODEGEN_UNITS = 1' 'Instrument uses one codegen unit'
    Assert-Match $out 'RUSTFLAGS = <unset>' 'Instrument clears RUSTFLAGS'
    Assert-Match $out 'VODKA_BUILD_ID = [0-9a-f]{12}-\d{14}' 'Instrument sets a build ID'
    Assert-Match $out 'cargo build --release --locked -p larp --target x86_64-pc-windows-msvc --features pgo-instrument' 'Instrument cargo command'
    Assert-Match $out 'pgo-instrument feature' 'Instrument says the profile is flushed before TerminateProcess'
    Assert-Match $out 'LLVM_PROFILE_FILE' 'Instrument prints recording instructions'
    Assert-Match $out 'Fast driving' 'Instrument names the driving session'
    Assert-Match $out 'does not start the game' 'Instrument never launches'
    Assert-True (-not (Test-Path -LiteralPath $profiles)) 'Instrument -DryRun creates no profile folder'
    Assert-True (-not (Test-Path -LiteralPath $instrumentTarget)) 'Instrument -DryRun creates no target folder'

    # Profiles left by an earlier build: refused, or moved aside with -Force.
    New-Item -ItemType Directory -Path $profiles | Out-Null
    [IO.File]::WriteAllText((Join-Path $profiles 'old.profraw'), 'old')
    Assert-Throws $pgo ($common + @{ Stage = 'Instrument'; TargetDir = $instrumentTarget }) 'earlier build' 'Instrument refuses stale profiles'
    $out = Invoke-Script $pgo ($common + @{ Stage = 'Instrument'; TargetDir = $instrumentTarget; Force = $true })
    Assert-Match $out 'would move 1 \.profraw' 'Instrument -Force -DryRun would move stale profiles'
    Assert-True (Test-Path -LiteralPath (Join-Path $profiles 'old.profraw')) 'Instrument -DryRun moves nothing'
    Remove-Item -LiteralPath (Join-Path $profiles 'old.profraw')

    # --- Merge -----------------------------------------------------------------------------
    # A stand-in llvm-profdata: merge concatenates its inputs, show prints a summary.
    $tools = Join-Path $temp 'tools'
    New-Item -ItemType Directory -Path $tools | Out-Null
    $fakePy = Join-Path $tools 'fake_profdata.py'
    [IO.File]::WriteAllText($fakePy, @'
import sys
args = sys.argv[1:]
if args[:1] == ["--version"]:
    print("fake llvm-profdata")
elif args[:1] == ["merge"]:
    out = next(a.split("=", 1)[1] for a in args if a.startswith("--output="))
    inputs = next(a.split("=", 1)[1] for a in args if a.startswith("--input-files="))
    with open(inputs, encoding="utf-8-sig") as listing, open(out, "wb") as merged:
        for name in filter(None, (line.strip() for line in listing)):
            merged.write(open(name, "rb").read())
elif args[:2] == ["show", "--detailed-summary"]:
    data = open(args[2], "rb").read()
    print("Instrumentation level: IR  entry_first = 0")
    print("Total functions: %d" % (data.count(b"fn") or 0))
    print("Maximum function count: 4096")
    print("Total count: 539000")
else:
    sys.exit(3)
'@)
    $fake = Join-Path $tools 'llvm-profdata.cmd'
    [IO.File]::WriteAllText($fake, "@echo off`r`n`"$($python.Source)`" -B `"%~dp0fake_profdata.py`" %*`r`n")
    $merge = $common + @{ Stage = 'Merge'; LlvmProfdata = $fake }

    $out = Invoke-Script $pgo $merge
    Assert-Match $out ([regex]::Escape($fake)) 'Merge -DryRun names the given llvm-profdata'
    Assert-Match $out 'No \.profraw files yet' 'Merge -DryRun reports missing profiles'
    $noProfile = $merge.Clone()
    $noProfile.Remove('DryRun')
    Assert-Throws $pgo $noProfile 'TerminateProcess' 'Merge without profiles explains the exit path'

    [IO.File]::WriteAllText((Join-Path $profiles 'vodka-1-a.profraw'), 'fn fn ')
    [IO.File]::WriteAllText((Join-Path $profiles 'vodka-2-b.profraw'), 'fn ')
    [IO.File]::WriteAllText((Join-Path $profiles 'vodka-3-c.profraw'), '')
    $out = Invoke-Script $pgo $merge
    Assert-Match $out '2 \.profraw file\(s\)' 'Merge -DryRun counts non-empty profiles'
    Assert-Match $out 'Skipping empty profile' 'Merge warns about an empty profile'
    Assert-True (-not (Test-Path -LiteralPath $merged)) 'Merge -DryRun writes no profile'

    $out = Invoke-Script $pgo $noProfile
    Assert-True (Test-Path -LiteralPath $merged -PathType Leaf) 'Merge writes the merged profile'
    Assert-True ([IO.File]::ReadAllText($merged) -eq 'fn fn fn ') 'Merge passes every non-empty input'
    Assert-Match $out 'Total functions: 3' 'Merge prints the function total'
    Assert-Match $out 'Total count: 539000' 'Merge prints the counter total'
    $info = Get-Content -Raw -LiteralPath "$merged.json" | ConvertFrom-Json
    Assert-True ($info.summary.'Total functions' -eq '3') 'Merge records the summary'
    Assert-True ($info.inputs.Count -eq 2) 'Merge records its inputs'
    Assert-True ($info.sha256 -eq (Get-FileHash -Algorithm SHA256 -LiteralPath $merged).Hash.ToLowerInvariant()) 'Merge records the hash'
    Assert-True (-not (Test-Path -LiteralPath "$merged.part")) 'Merge leaves no partial file'
    Assert-True (-not (Test-Path -LiteralPath "$merged.inputs.txt")) 'Merge leaves no input list'
    Assert-Throws $pgo $noProfile 'Pass -Force' 'Merge refuses to replace a profile'
    $force = $noProfile.Clone()
    $force.Force = $true
    Invoke-Script $pgo $force | Out-Null
    Assert-True (Test-Path -LiteralPath $merged -PathType Leaf) 'Merge -Force replaces the profile'

    # A profile with no functions is refused and not left behind.
    $emptyMerged = Join-Path $temp 'out\empty.profdata'
    $emptyProfiles = Join-Path $temp 'empty-profiles'
    New-Item -ItemType Directory -Path $emptyProfiles | Out-Null
    [IO.File]::WriteAllText((Join-Path $emptyProfiles 'x.profraw'), 'no functions')
    Assert-Throws $pgo @{ Stage = 'Merge'; LlvmProfdata = $fake; ProfileDir = $emptyProfiles; MergedProfile = $emptyMerged } `
        'no functions' 'Merge refuses an empty profile'
    Assert-True (-not (Test-Path -LiteralPath $emptyMerged)) 'Merge keeps no empty profile'

    # --- Build -DryRun ---------------------------------------------------------------------
    $build = $common + @{ Stage = 'Build'; TargetDir = $useTarget }
    $out = Invoke-Script $pgo $build
    Assert-Match $out ([regex]::Escape("-Cprofile-use=$merged")) 'Build uses the merged profile'
    Assert-Match $out 'CARGO_ENCODED_RUSTFLAGS = -Ctarget-cpu=x86-64-v3 ' 'Build targets x86-64-v3'
    Assert-Match $out 'CARGO_PROFILE_RELEASE_LTO = fat' 'Build uses fat LTO'
    Assert-Match $out 'CARGO_PROFILE_RELEASE_CODEGEN_UNITS = 1' 'Build uses one codegen unit'
    Assert-Match $out '3 functions' 'Build reads the merge record'
    Assert-Match $out "cargo build --release --locked -p larp --target x86_64-pc-windows-msvc'" 'Build cargo command'
    Assert-True ($out -notmatch 'pgo-instrument') 'Build leaves out the pgo-instrument feature (no profile runtime)'
    Assert-True (-not (Test-Path -LiteralPath $useTarget)) 'Build -DryRun creates no target folder'
    [IO.File]::AppendAllText($merged, 'tampered')
    Assert-Throws $pgo $build 'changed after Merge' 'Build refuses a profile changed after Merge'
    $out = Invoke-Script $pgo @{ Stage = 'Build'; TargetDir = $useTarget; ProfileDir = $profiles; MergedProfile = (Join-Path $temp 'missing.profdata'); DryRun = $true }
    Assert-Match $out 'No merged profile' 'Build -DryRun reports a missing profile'
    Assert-Throws $pgo @{ DryRun = $true } 'Pass -Stage' 'build-pgo needs a stage'

    # --- bench-regression.ps1 ------------------------------------------------------------
    $logs = Join-Path $temp 'logs'
    $writer = @'
import sys
sys.path.insert(0, sys.argv[1])
import test_bench_parse as t
root = sys.argv[2]
for name, kwargs in {
    "base/a.log": dict(fps=60.0, hitches=(70.0,)), "base/b.log": dict(fps=61.0),
    "good/a.log": dict(fps=61.0), "good/b.log": dict(fps=62.0),
    "bad/a.log": dict(fps=55.0, hitches=(70.0, 80.0, 90.0)), "bad/b.log": dict(fps=54.0),
}.items():
    import os
    os.makedirs(os.path.dirname(os.path.join(root, name)), exist_ok=True)
    open(os.path.join(root, name), "w", encoding="utf-8").write(t.session(**kwargs))
'@
    $writerPath = Join-Path $tools 'write_logs.py'
    [IO.File]::WriteAllText($writerPath, $writer)
    & $python.Source -B $writerPath $PSScriptRoot $logs
    if ($LASTEXITCODE -ne 0) { throw 'Could not write the synthetic logs.' }

    $reports = Join-Path $temp 'reports'
    $out = Invoke-Script $bench @{ Baseline = "$logs\base"; Candidate = "$logs\good"; OutDir = $reports; DryRun = $true }
    Assert-Match $out 'Baseline \(baseline\): 2 log\(s\)' 'bench -DryRun lists the baseline'
    Assert-Match $out 'bench_parse\.py --baseline' 'bench -DryRun prints the command'
    Assert-Match $out '--fail-on-regression' 'bench gates by default'
    Assert-True (-not (Test-Path -LiteralPath $reports)) 'bench -DryRun writes nothing'

    $out = Invoke-Script $bench @{ Baseline = "$logs\base"; Candidate = "$logs\good"; OutDir = $reports; SkipSeconds = 5 }
    Assert-True ($LASTEXITCODE -eq 0) "bench passes an improvement (exit $LASTEXITCODE)"
    Assert-True (Test-Path -LiteralPath (Join-Path $reports 'report.html') -PathType Leaf) 'bench writes report.html'
    $report = Get-Content -Raw -LiteralPath (Join-Path $reports 'report.json') | ConvertFrom-Json
    Assert-True ($report.comparison.regression -eq $false) 'bench report: no regression'
    Assert-True ($report.settings.skip_seconds -eq 5) 'bench passes -SkipSeconds'

    $badReports = Join-Path $temp 'bad-reports'
    $out = Invoke-Script $bench @{ Baseline = "$logs\base"; Candidate = "$logs\bad"; OutDir = $badReports }
    Assert-True ($LASTEXITCODE -eq 1) "bench exits 1 on a regression (exit $LASTEXITCODE)"
    Assert-Match $out 'Regression' 'bench says regression'
    $out = Invoke-Script $bench @{ Baseline = "$logs\base"; Candidate = "$logs\bad"; OutDir = $badReports; ReportOnly = $true }
    Assert-True ($LASTEXITCODE -eq 0) "bench -ReportOnly exits 0 (exit $LASTEXITCODE)"

    $p99 = @{ Baseline = "$logs\base"; Candidate = "$logs\good"; OutDir = $badReports; MaxP99IncreasePct = 1; DryRun = $true }
    Assert-Match (Invoke-Script $bench $p99) '--max-p99-increase-pct 1' 'bench passes the optional p99 gate'
    Assert-Throws $bench @{ Baseline = "$logs\missing"; Candidate = "$logs\good"; DryRun = $true } 'does not exist' 'bench refuses a missing log'
    Assert-Throws $bench @{ Baseline = "$logs\base"; Candidate = "$logs\base"; DryRun = $true } 'both sides' 'bench refuses the same log on both sides'
    Assert-Throws $bench @{ Baseline = "$logs\base"; DryRun = $true } 'Pass -Baseline and -Candidate' 'bench needs both sides'
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
}
Write-Host "build-pgo.ps1 and bench-regression.ps1: $script:passed checks passed."
