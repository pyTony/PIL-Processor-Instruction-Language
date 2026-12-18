param([string]$Program, [switch]$Check)
$ErrorActionPreference = 'Stop'
& "$PSScriptRoot/build.ps1"
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $buildRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
    if ($Check) { "quit" | & "$buildRoot/debug/pil.exe" --repl }
    elseif (!$Program) { & "$buildRoot/debug/pil.exe" --repl }
    else {
        & "$buildRoot/debug/pil.exe" --repl --load $Program
    }
    if ($LASTEXITCODE -ne 0) { throw 'pil failed' }
} finally { Pop-Location }
