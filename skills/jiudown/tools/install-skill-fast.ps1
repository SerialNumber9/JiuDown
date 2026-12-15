#requires -Version 5.1
# Install the same small, self-contained skill directory for the caller unless explicit targets are supplied.
param(
    [string[]] $Agents = @('auto'),
    [switch] $Full
)
$ErrorActionPreference = 'Stop'
$source = Split-Path -Parent $PSScriptRoot
if ($Agents.Count -eq 1 -and $Agents[0] -eq 'auto') {
    . (Join-Path $PSScriptRoot 'resolve-agent.ps1')
    $Agents = @(Get-JiuDownCaller)
}
if (!$Agents.Count) { throw 'Missing agent target' }
$codex = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
$homes = @{
    codex = $codex
    dsh = Join-Path $env:USERPROFILE '.dsh'
    antigravity = Join-Path $env:USERPROFILE '.gemini/config'
}
$targets = @()
foreach ($agent in (($Agents -join ',') -split ',' | Select-Object -Unique)) {
    if (!$homes.ContainsKey($agent)) { throw "Expected antigravity, codex or dsh, got $agent" }
    $dest = Join-Path $homes[$agent] 'skills\jiudown'
    if (Get-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue) {
        $current = Join-Path $dest 'scripts\runtime.json'
        if ((Get-Item -LiteralPath $dest -Force).LinkType -or
            !(Test-Path -LiteralPath (Join-Path $dest 'SKILL.md') -PathType Leaf) -or
            !(Test-Path -LiteralPath $current) -or
            [IO.File]::ReadAllText($current) -ne [IO.File]::ReadAllText("$source\scripts\runtime.json")) {
            throw "Existing skill left intact. Move it aside before upgrading: $dest"
        }
        Write-Host "Already installed: $dest"
    } else { $targets += $dest }
}
$manager = Join-Path $source 'scripts\runtime.ps1'
# Register Antigravity even offline. Its wrapper fetches the core on first use.
$cli = $null
if ($Full -or ($Agents -join ',') -ne 'antigravity') { $cli = & $manager core }
if ($Full) {
    foreach ($group in 'scrape','bt','media','project') { & $manager $group }
}
foreach ($dest in $targets) {
    $parent = Split-Path -Parent $dest
    $stage = Join-Path $parent ('.jiudown-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stage) | Out-Null
    try {
        foreach ($name in 'SKILL.md','LICENSES.md','README.md','references','scripts') {
            Copy-Item -LiteralPath (Join-Path $source $name) -Destination $stage -Recurse
        }
        $worker = Join-Path $stage 'tools\scrape-worker'
        [IO.Directory]::CreateDirectory($worker) | Out-Null
        foreach ($name in 'static_cli.py','resource_types.py') {
            Copy-Item -LiteralPath (Join-Path $source "tools\scrape-worker\$name") -Destination $worker
        }
        [IO.Directory]::Move($stage, $dest)
        Write-Host "Installed: $dest"
    } finally {
        if ([IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage, $true) }
    }
}
if ($cli) { Write-Host "Shared native core: $cli" }
