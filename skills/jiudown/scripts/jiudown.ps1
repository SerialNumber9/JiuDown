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
$static = Join-Path $root 'tools/scrape-worker/static_cli.py'
foreach ($python in @('python.exe', 'py.exe', 'python3.exe')) {
    if (Get-Command $python -CommandType Application -ErrorAction SilentlyContinue) {
        if ($python -eq 'py.exe') { & $python -3 $static @args }
        else { & $python $static @args }
        exit $LASTEXITCODE
    }
}
Write-Error 'Install Python 3.9+ or provide JIUDOWN_SKILL_CLI'
exit 127
