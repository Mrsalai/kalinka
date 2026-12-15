<#
.SYNOPSIS
  The elevated half of profile-cpu.ps1: starts samply on one process, waits, and stops
  only what it started. Run by profile-cpu.ps1 through an administrator prompt; the
  paths arrive as -File parameters, never pasted into script text.

.DESCRIPTION
  The "NT Kernel Logger" session is stopped only when it is provably this run's: it must log
  to -Etl, a file in the fresh output folder this run chose (kernel-session.ps1 holds the
  rule and scripts\tests\perf-kernel-session.ps1 replays the races). If another tool holds the
  session before, during or after the recording, it is left running and the run reports an
  incomplete trace.

  Before anything is written, the output folder and its parents must be ordinary folders and
  the files written must not be links (safe-paths.ps1). samply runs only if its SHA-256 is the
  one profile-cpu.ps1 showed, checked on a handle that keeps it from being replaced until the
  process has started.
#>
param(
    [Parameter(Mandatory)][string]$Samply,
    [Parameter(Mandatory)][string]$SamplySha256,
    [Parameter(Mandatory)][int]$ProcessId,
    [Parameter(Mandatory)][int]$RateHz,
    [Parameter(Mandatory)][int]$DurationS,
    [Parameter(Mandatory)][string]$Out,
    [Parameter(Mandatory)][string]$Etl,
    [Parameter(Mandatory)][string]$Log
)
$ErrorActionPreference = 'Continue'
. (Join-Path $PSScriptRoot 'kernel-session.ps1')
. (Join-Path $PSScriptRoot 'safe-paths.ps1')
# No transcript yet: a folder that fails these checks is not written to at all.
Assert-NoReparsePath (Split-Path -Parent $Log)
foreach ($f in $Log, $Out, $Etl) { Assert-NotReparseFile $f }
Start-Transcript -LiteralPath $Log -Force | Out-Null
try {
    # Quote each argument for the command line (a path may contain spaces or apostrophes;
    # Windows paths cannot contain a double quote).
    $argv = @('record', '-p', "$ProcessId", '-r', "$RateHz", '-s', '-o', "`"$Out`"")
    $r = Invoke-ScopedKernelRecording -Etl $Etl -DurationS $DurationS `
        -GetSession { Get-EtwTraceSession -Name $script:KernelSessionName -ErrorAction SilentlyContinue } `
        -StopSession { Stop-EtwTraceSession -Name $script:KernelSessionName -ErrorAction Continue } `
        -StartRecorder {
            $pin = Open-PinnedExe $Samply $SamplySha256
            try { Start-Process -FilePath $Samply -PassThru -WindowStyle Hidden -ArgumentList $argv }
            finally { $pin.Dispose() }
        }
    $r.Messages
    "outcome: $($r.Outcome) (session ours: $($r.Owned), stopped by this run: $($r.Stopped))"
    Get-ChildItem -LiteralPath (Split-Path -Parent $Out) | ForEach-Object { "$($_.Name) $($_.Length)" }
} finally {
    Stop-Transcript | Out-Null
}
