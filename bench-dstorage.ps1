$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    $env:CARGO_HOME = "$PWD\.local-cargo"
    $env:RUSTUP_HOME = "$PWD\.local-rustup"
    $env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
    $env:DXC = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\dxc.exe'
    $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
    cmd /c 'call "C:\Program Files\Microsoft Visual Studio\18\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --release -p larp-hle --lib modules::dstorage::queue_tests --locked -j 32 -- --include-ignored --nocapture --test-threads=1'
    if ($LASTEXITCODE -ne 0) { throw 'DirectStorage tests failed' }
} finally {
    Pop-Location
}
