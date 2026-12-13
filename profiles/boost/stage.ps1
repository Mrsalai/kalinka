# Assemble a fresh Boost overlay. Never write into a running installation.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$BuiltShaders = (Join-Path $PSScriptRoot '../../target/shader-replace'),
    [string]$Executable = (Join-Path $PSScriptRoot '../../target/release/vodka.exe')
)
$ErrorActionPreference = 'Stop'
if (Test-Path -LiteralPath $Destination) { throw "Destination already exists: $Destination" }
$exe = Get-Item -LiteralPath $Executable
if ($exe.PSIsContainer) { throw "Expected a compiled vodka.exe" }
$manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'sha256.json') -Raw | ConvertFrom-Json
$files = foreach ($entry in $manifest.PSObject.Properties) {
    $name = $entry.Name
    if ($name -notmatch '^(nvidia-od/)?[a-zA-Z0-9_.-]+\.(dxil|interface|views)$') {
        throw "Unexpected shader path: $name"
    }
    $source = Join-Path $PSScriptRoot "shader-replace/$name"
    if (!(Test-Path -LiteralPath $source -PathType Leaf)) { $source = Join-Path $BuiltShaders $name }
    if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $entry.Value) {
        throw "Unexpected shader bytes: $name. Check the DXC version and build inputs."
    }
    [pscustomobject]@{ Name = $name; Source = $source }
}
$dir = (New-Item -ItemType Directory -Path $Destination).FullName
New-Item -ItemType Directory -Path (Join-Path $dir 'shader-replace/nvidia-od') -Force | Out-Null
foreach ($file in $files) {
    Copy-Item -LiteralPath $file.Source -Destination (Join-Path $dir "shader-replace/$($file.Name)")
}
foreach ($name in 'gather.tsv', 'play-boost.cmd', 'play-boost-streamline.cmd') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $dir
}
Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $dir 'vodka.exe')
Write-Output "Staged $($files.Count) verified shader files and the executable in $dir"
