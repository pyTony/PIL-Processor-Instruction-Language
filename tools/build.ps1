param([switch]$Release)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $profile = 'debug'
    if ($Release) { $profile = 'release'; cargo build --locked --release }
    else { cargo build --locked }
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    $buildRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    Write-Output "Built $buildRoot/$profile/pil.exe"
} finally { Pop-Location }
