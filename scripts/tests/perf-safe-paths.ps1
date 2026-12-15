<#
.SYNOPSIS
  Regression test for scripts\perf\safe-paths.ps1: the checks the CPU profiler's elevated
  half makes before it writes or runs anything as administrator. Uses a junction (no
  elevation needed) and a copy of a system executable as a stand-in for samply.

  powershell -NoProfile -ExecutionPolicy Bypass -File scripts\tests\perf-safe-paths.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\perf\safe-paths.ps1')

$root = Join-Path ([IO.Path]::GetTempPath()) ('vodka-safe-paths-' + [guid]::NewGuid().ToString('N'))
$failures = 0
function Check([string]$Name, [scriptblock]$Body) {
    try { & $Body; "ok    $Name" } catch { "FAIL  $Name : $($_.Exception.Message)"; $script:failures++ }
}
function Throws([scriptblock]$Body, [string]$Like) {
    try { & $Body } catch {
        if ($_.Exception.Message -notlike $Like) { throw "threw '$($_.Exception.Message)', expected like '$Like'" }
        return
    }
    throw "did not throw"
}

try {
    $real = New-Item -ItemType Directory -Path (Join-Path $root 'real\out')
    $target = New-Item -ItemType Directory -Path (Join-Path $root 'elsewhere')
    $junction = Join-Path $root 'link'
    cmd /c mklink /J "$junction" "$target" | Out-Null
    if (-not (Test-Path -LiteralPath $junction)) { throw "could not create the test junction" }
    New-Item -ItemType Directory -Path (Join-Path $junction 'out') | Out-Null
    $exe = Join-Path $root 'samply.exe'
    Copy-Item "$env:SystemRoot\System32\where.exe" $exe

    Check 'an ordinary output folder passes' { Assert-NoReparsePath $real.FullName }
    Check 'a junction as the output folder is refused' { Throws { Assert-NoReparsePath $junction } '*junction or symbolic link*' }
    Check 'a folder below a junction is refused' { Throws { Assert-NoReparsePath (Join-Path $junction 'out') } '*junction or symbolic link*' }
    Check 'a missing output file is fine, a junction in its place is refused' {
        Assert-NotReparseFile (Join-Path $real.FullName 'vodka-cpu.json.gz')
        Throws { Assert-NotReparseFile $junction } '*junction or symbolic link*'
    }
    Check 'samply must be an absolute path to an .exe' {
        Throws { Get-SamplyCheck 'samply.exe' } '*absolute path*'
        Throws { Get-SamplyCheck (Join-Path $root 'samply.cmd') } '*must be an .exe*'
    }
    $check = Get-SamplyCheck $exe
    Check 'the check reports the full path and a SHA-256' {
        if ($check.Path -ne (Get-Item $exe).FullName -or $check.Sha256 -notmatch '^[0-9A-F]{64}$') { throw "got $($check.Path) $($check.Sha256)" }
    }
    Check 'a pinned samply cannot be replaced while its handle is open' {
        $pin = Open-PinnedExe $exe $check.Sha256
        try {
            Throws { [IO.File]::WriteAllBytes($exe, [byte[]](1, 2, 3)) } '*'
            Throws { Remove-Item -LiteralPath $exe -Force } '*'
        } finally { $pin.Dispose() }
    }
    Check 'a samply that changed after the check is refused' {
        Copy-Item "$env:SystemRoot\System32\whoami.exe" $exe -Force
        Throws { Open-PinnedExe $exe $check.Sha256 } '*changed*'
    }
} finally {
    if (Test-Path -LiteralPath (Join-Path $root 'link')) { cmd /c rmdir (Join-Path $root 'link') | Out-Null }
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
if ($failures) { "$failures case(s) failed"; exit 1 }
'all cases passed'
