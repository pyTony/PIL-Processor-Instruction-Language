param([int]$Iterations = 10000, [int]$Samples = 5)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    & cargo bench --locked -p pil --bench execution -- compare $Iterations $Samples
    if ($LASTEXITCODE -ne 0) { throw 'backend comparison failed' }
} finally { Pop-Location }
