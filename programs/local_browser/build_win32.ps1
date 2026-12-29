param(
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$fpcCmd = Get-Command fpc -ErrorAction SilentlyContinue
if ($fpcCmd) {
    $fpc = $fpcCmd.Source
    $binDir = Split-Path -Parent $fpc
} elseif ($env:FPC_BIN -and (Test-Path (Join-Path $env:FPC_BIN "fpc.exe"))) {
    $binDir = $env:FPC_BIN
    $fpc = Join-Path $binDir "fpc.exe"
} else {
    throw "Free Pascal (fpc.exe) not found on PATH or in FPC_BIN."
}

$ld = Join-Path $binDir "ld.exe"
if (-not (Test-Path $ld)) {
    $ldCmd = Get-Command ld -ErrorAction SilentlyContinue
    if ($ldCmd) { $ld = $ldCmd.Source } else { throw "ld.exe not found next to fpc.exe or on PATH." }
}

$resolvedOutDir = ""
if ($OutDir) {
    $resolvedOutDir = [System.IO.Path]::GetFullPath((Join-Path (Get-Location).Path $OutDir))
    if ([System.IO.Path]::IsPathRooted($OutDir)) {
        $resolvedOutDir = $OutDir
    }
}

Push-Location $here
try {
    & $fpc -O2 -Cn -Twin32 pilbrow.pas
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & $ld --subsystem windows:4.0 -e _WinMainCRTStartup -s pilbrow.o libimppilbrow.a -o pilbrow.exe
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $size = (Get-Item "pilbrow.exe").Length
    Write-Host "Built pilbrow.exe ($size bytes)"

    if ($resolvedOutDir) {
        New-Item -ItemType Directory -Force $resolvedOutDir | Out-Null
        Copy-Item -Force "pilbrow.exe" (Join-Path $resolvedOutDir "PILBROW.EXE")
        Write-Host "Copied to $(Join-Path $resolvedOutDir 'PILBROW.EXE')"
    }
} finally {
    Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $here "pilbrow.o"), (Join-Path $here "pilbrow.ppu"), (Join-Path $here "libimppilbrow.a")
    Pop-Location
}
