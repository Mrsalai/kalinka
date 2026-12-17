param(
    [Parameter(Mandatory=$true)][string]$Profile,
    [Parameter(Mandatory=$true)][string]$SdkInclude,
    [Parameter(Mandatory=$true)][string]$Dxc
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$profileDir = (Resolve-Path -LiteralPath $Profile).Path
$sdkDir = (Resolve-Path -LiteralPath $SdkInclude).Path
$dxcExe = (Resolve-Path -LiteralPath $Dxc).Path
$marker = Join-Path $profileDir 'safe-build.ready'
$helperMarker = Join-Path $profileDir 'safe-helper.ready'
$transcodeMarker = Join-Path $profileDir 'safe-transcode.ready'
Remove-Item -LiteralPath $marker -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $helperMarker -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $transcodeMarker -ErrorAction SilentlyContinue
$env:VODKA_NTC_SDK_INCLUDE = $sdkDir
$helperTmp = Join-Path $profileDir 'ntc\ntc-mapped-helper.new.dxil'
$helper = Join-Path $profileDir 'ntc\ntc-mapped-helper.dxil'
$transcodeTmp = Join-Path $profileDir 'ntc\ntc-transcode.new.dxil'
$transcode = Join-Path $profileDir 'ntc\ntc-transcode.dxil'
Push-Location $repo
try {
    & $dxcExe -T lib_6_6 -O3 -I $sdkDir -Fo $helperTmp (Join-Path $repo 'tools\ntc_link_helper.hlsl')
    if ($LASTEXITCODE -ne 0) { throw "NTC helper compilation failed: $LASTEXITCODE" }
    & $dxcExe -T cs_6_6 -E main -O3 -I $sdkDir -Fo $transcodeTmp (Join-Path $repo 'tools\ntc_to_bc1.hlsl')
    if ($LASTEXITCODE -ne 0) { throw "NTC transcode shader compilation failed: $LASTEXITCODE" }
    & cargo build --release -p larp --features ntc
    if ($LASTEXITCODE -ne 0) { throw "NTC runner build failed: $LASTEXITCODE" }
    $binary = Join-Path $repo 'target\release\vodka.exe'
    $staged = Join-Path $profileDir 'runner\vodka.exe'
    Copy-Item -LiteralPath $binary -Destination $staged -Force
    Move-Item -LiteralPath $helperTmp -Destination $helper -Force
    Move-Item -LiteralPath $transcodeTmp -Destination $transcode -Force
    $dxcDir = Split-Path -Parent $dxcExe
    foreach ($name in @('dxcompiler.dll', 'dxil.dll')) {
        Copy-Item -LiteralPath (Join-Path $dxcDir $name) -Destination (Join-Path $profileDir "dxc\$name") -Force
    }
    # The NVIDIA CLI links DirectStorage even when encoding local images.
    # Stage the runtime shipped with that SDK next to the executable.
    $ntcRuntime = Join-Path $env:TEMP 'codex-ntc-release\sdk\bin\windows-x64'
    foreach ($name in @('dstoragecore.dll', 'dstorage.dll')) {
        $source = Join-Path $ntcRuntime $name
        $destination = Join-Path $profileDir "ntc\$name"
        if (Test-Path -LiteralPath $source -PathType Leaf) {
            $same = (Test-Path -LiteralPath $destination -PathType Leaf) -and
                ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -eq (Get-FileHash -LiteralPath $destination -Algorithm SHA256).Hash)
            if (-not $same) { Copy-Item -LiteralPath $source -Destination $destination -Force }
        } elseif (-not (Test-Path -LiteralPath $destination -PathType Leaf)) {
            throw "NTC encoder dependency missing: $name"
        }
    }
    foreach ($name in @('texture_ntc_batch.py', 'texture_ntc_chain.py', 'texture_ntc_telemetry.py')) {
        Copy-Item -LiteralPath (Join-Path $repo "tools\$name") -Destination (Join-Path $profileDir "tools\$name") -Force
    }
    (Get-FileHash -LiteralPath $helper -Algorithm SHA256).Hash | Set-Content -LiteralPath $helperMarker -NoNewline
    (Get-FileHash -LiteralPath $transcode -Algorithm SHA256).Hash | Set-Content -LiteralPath $transcodeMarker -NoNewline
    (Get-FileHash -LiteralPath $staged -Algorithm SHA256).Hash | Set-Content -LiteralPath $marker -NoNewline
} finally {
    Pop-Location
    Remove-Item -LiteralPath $helperTmp -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $transcodeTmp -ErrorAction SilentlyContinue
}
