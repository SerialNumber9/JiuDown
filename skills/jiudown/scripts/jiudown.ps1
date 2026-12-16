$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
function Invoke-StaticSkill {
    $static = Join-Path $root 'tools/scrape-worker/static_cli.py'
    foreach ($python in @('python.exe', 'py.exe', 'python3.exe')) {
        if (Get-Command $python -CommandType Application -ErrorAction SilentlyContinue) {
            if ($python -eq 'py.exe') { & $python -3 $static @args }
            else { & $python $static @args }
            exit $LASTEXITCODE
        }
    }
    throw 'Static mode requires Python 3.9+'
}

if ($args -contains '--capture') {
    if ($args[0] -ne 'read' -or $args -notcontains '--dynamic' -or
        $args -contains '--preview' -or $args -contains '--article') {
        throw 'Use read URL --dynamic --capture for native resource discovery.'
    }
    $args = @($args | Where-Object { $_ -ne '--capture' })
    $useCapture = $true
} else { $useCapture = $false }
# Use an isolated browser for rendered HTML. Native mode retains network capture.
if ($args[0] -in 'read','fetch' -and $args -contains '--dynamic' -and
    $useCapture -eq $false -and $env:JIUDOWN_NATIVE_CAPTURE -ne '1' -and
    (Get-Command python.exe,py.exe,python3.exe -CommandType Application -ErrorAction SilentlyContinue)) {
    Invoke-StaticSkill @args
}
if ($args[0] -eq 'read' -and ($args -contains '--preview' -or $args -contains '--article')) {
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    Invoke-StaticSkill @args
}
if ($env:JIUDOWN_SKILL_CLI) {
    & $env:JIUDOWN_SKILL_CLI @args
    exit $LASTEXITCODE
}

if ($env:JIUDOWN_STATIC -eq '1' -or ($args[0] -eq 'download' -and $args -contains '--out')) {
    Invoke-StaticSkill @args
    exit $LASTEXITCODE
}
$bundled = Join-Path $root 'jiudown-skill.exe'
if (Test-Path -LiteralPath $bundled) {
    & $bundled @args
    exit $LASTEXITCODE
}
$manager = Join-Path $PSScriptRoot 'runtime.ps1'
try {
    $cli = & $manager core
} catch {
    if ($args[0] -notin @('read','fetch','doctor') -or $args -contains '--dynamic') { throw }
    [Console]::Error.WriteLine("Native runtime unavailable. Static fallback: $_")
    Invoke-StaticSkill @args
    exit $LASTEXITCODE
}
if ($args[0] -in 'project','pixiv','get','auth','x-auth') {
    $projectArgs = @($args)
    if ($args[0] -eq 'project') { $projectArgs = @($args | Select-Object -Skip 1) }
    & $manager project
    if ($projectArgs[0] -in 'probe','get','read','x-profile') {
        if ($projectArgs -like 'magnet:*' -or $projectArgs -like '*.torrent') { & $manager bt }
        else {
            & $manager media
            if ($projectArgs -contains '--dynamic') { & $manager scrape }
        }
    }
    $oldPortable = $env:JIUDOWN_PORTABLE
    try {
        $env:JIUDOWN_PORTABLE = '1'
        & (Join-Path (Split-Path -Parent $cli) 'jiudown-cli.exe') @projectArgs
        exit $LASTEXITCODE
    } finally { $env:JIUDOWN_PORTABLE = $oldPortable }
}
$oldRoot = $env:JIUDOWN_SKILL_ROOT
$oldManager = $env:JIUDOWN_RUNTIME_MANAGER
try {
    $env:JIUDOWN_RUNTIME_MANAGER = $manager
    if (!$oldRoot) { $env:JIUDOWN_SKILL_ROOT = Join-Path $env:LOCALAPPDATA 'JiuDown\skill' }
    & $cli @args
    exit $LASTEXITCODE
} finally {
    $env:JIUDOWN_SKILL_ROOT = $oldRoot
    $env:JIUDOWN_RUNTIME_MANAGER = $oldManager
}
