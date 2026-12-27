param([int]$Iterations = 1000, [int]$Samples = 3, [switch]$Uncached)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot -Parent)
try {
    $benchArgs = @($Iterations, $Samples)
    if ($Uncached) { $benchArgs += '--uncached' }
    & cargo bench --locked -p pil --bench execution -- interpreter @benchArgs
    if ($LASTEXITCODE -ne 0) { throw 'benchmark failed' }
} finally { Pop-Location }
