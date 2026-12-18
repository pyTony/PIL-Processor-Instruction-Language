param([string]$Program)
$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
try {
    if ($Program) { & ./pil.exe --repl --load $Program }
    else { & ./pil.exe --repl }
    if ($LASTEXITCODE -ne 0) { throw 'pil failed' }
} finally { Pop-Location }
