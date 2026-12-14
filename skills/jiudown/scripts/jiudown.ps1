$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($env:JIUDOWN_SKILL_CLI) {
    & $env:JIUDOWN_SKILL_CLI @args
    exit $LASTEXITCODE
}
foreach ($candidate in @(
    (Join-Path $root 'target/release/jiudown-skill.exe'),
    (Join-Path $root 'jiudown-skill.exe')
)) {
    if (Test-Path -LiteralPath $candidate) {
        & $candidate @args
        exit $LASTEXITCODE
    }
}
Write-Error 'jiudown-skill CLI not found'
exit 127
