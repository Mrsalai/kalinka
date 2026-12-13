# Run with Windows PowerShell. Downloads nothing: every script run uses -WhatIf.
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot '..\get-runtimes.ps1'
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('vodka-runtimes-[test]-' + [guid]::NewGuid().ToString('N'))

function Invoke-Script([string[]]$Arguments) {
    # Windows PowerShell treats redirected native errors as terminating under Stop.
    $ErrorActionPreference = 'Continue'
    $output = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $script @Arguments 2>&1 | Out-String
    @{ Code = $LASTEXITCODE; Output = $output }
}

function Assert-Run($Run, [string]$Pattern, [switch]$Fails) {
    if (($Run.Code -ne 0) -ne [bool]$Fails -or $Run.Output -notmatch $Pattern) {
        throw "Expected '$Pattern', got exit $($Run.Code):`n$($Run.Output)"
    }
}

$modulePath = $env:PSModulePath
try {
    [void][IO.Directory]::CreateDirectory((Join-Path $fixture 'D3D12'))

    # The destination defaults to the folder above scripts.
    Assert-Run (Invoke-Script '-Components', 'D3D12', '-WhatIf') 'D3D12'

    # -File passes a comma-separated list as one string.
    $run = Invoke-Script '-Destination', $fixture, '-Components', 'D3D12,SDL3', '-WhatIf'
    Assert-Run $run 'Agility SDK'
    Assert-Run $run 'SDL3'
    Assert-Run (Invoke-Script '-Destination', $fixture, '-Components', 'D3D12,nope', '-WhatIf') 'Unknown component' -Fails

    # Stand in for PowerShell 7's utility module, which has no Get-FileHash function.
    $shadow = Join-Path $fixture 'modules\Microsoft.PowerShell.Utility'
    [void][IO.Directory]::CreateDirectory($shadow)
    [IO.File]::WriteAllText((Join-Path $shadow 'Microsoft.PowerShell.Utility.psd1'),
        "@{ ModuleVersion = '7.0.0.0'; NestedModules = 'Microsoft.PowerShell.Commands.Utility'; CmdletsToExport = '*'; FunctionsToExport = @() }")
    [IO.File]::WriteAllText((Join-Path $fixture 'D3D12\D3D12Core.dll'), 'not the runtime')
    $env:PSModulePath = (Join-Path $fixture 'modules') + ';' + $modulePath
    Assert-Run (Invoke-Script '-Destination', $fixture, '-Components', 'D3D12', '-WhatIf') 'Agility SDK'
    $env:PSModulePath = $modulePath

    # A matching hash passes and any other is reported with both values.
    $ast = [Management.Automation.Language.Parser]::ParseFile($script, [ref]$null, [ref]$null)
    $check = $ast.Find({ param($node) $node.Name -eq 'Get-VerificationError' }, $true)
    . ([scriptblock]::Create($check.Extent.Text))
    $file = Join-Path $fixture 'abc.txt'
    [IO.File]::WriteAllText($file, 'abc')
    $hash = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'
    if (Get-VerificationError $file $hash) { throw 'A matching hash was rejected.' }
    if ((Get-VerificationError $file ('0' * 64)) -notmatch $hash) { throw 'A wrong hash was accepted.' }
} finally {
    $env:PSModulePath = $modulePath
    if (Test-Path -LiteralPath $fixture) { Remove-Item -LiteralPath $fixture -Recurse -Force }
}
Write-Host 'get-runtimes tests passed.'
