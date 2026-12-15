#requires -Version 5.1
param(
    [string] $Repo = (Split-Path -Parent $PSScriptRoot),
    [string[]] $Agents = @('auto'),
    [ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')]
    [string] $DshProfile = 'desktop',
    [switch] $SkillOnly,
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
$name = 'jiudown'
$repo = (Resolve-Path -LiteralPath $Repo).Path
if (-not (Test-Path -LiteralPath (Join-Path $repo 'SKILL.md'))) {
    throw "Not a skill directory: $repo"
}

if ($Agents.Count -eq 1 -and $Agents[0] -eq 'auto') {
    . (Join-Path $PSScriptRoot 'resolve-agent.ps1')
    $Agents = @(Get-JiuDownCaller)
}

$agentHomes = [ordered]@{
    'antigravity' = Join-Path $env:USERPROFILE ".gemini\config"
    'claude'      = Join-Path $env:USERPROFILE ".claude"
    'codex'       = Join-Path $env:USERPROFILE ".codex"
    'dsh'         = Join-Path $env:USERPROFILE ".dsh"
    'cursor'      = Join-Path $env:USERPROFILE ".cursor"
    'gemini'      = Join-Path $env:USERPROFILE ".gemini"
}

if ($env:CODEX_HOME) { $agentHomes['codex'] = $env:CODEX_HOME }
$agentTargets = [ordered]@{}
foreach ($k in $agentHomes.Keys) {
    $agentTargets[$k] = Join-Path $agentHomes[$k] "skills\$name"
}

$selected = @()
foreach ($entry in $Agents) {
    foreach ($part in ($entry -split ',')) {
        $key = $part.Trim().ToLowerInvariant()
        if ($key -eq 'all' -and $Agents.Count -eq 1 -and $entry -eq 'all') {
            $selected = @($agentTargets.Keys)
        } elseif ($agentTargets.Contains($key)) {
            if ($selected -notcontains $key) { $selected += $key }
        } elseif ($key) {
            throw "Unknown agent target '$key'. Supported: auto, all, $($agentTargets.Keys -join ', ')"
        }
    }
}

if (!$selected.Count) { throw 'Missing agent target' }

# Keep Antigravity in its native configuration root, outside cross-agent discovery.
if ($selected -contains 'antigravity') {
    & (Join-Path $repo 'tools/install-skill-fast.ps1') -Agents antigravity
    $selected = @($selected | Where-Object { $_ -ne 'antigravity' })
    if (!$selected.Count) { return }
}

$native = @($selected | Where-Object { $_ -in 'claude','codex','dsh' })
if ($native.Count) {
    & (Join-Path $repo 'tools/install-skill-fast.ps1') -Agents $native -DshProfile $DshProfile -SkillOnly:$SkillOnly
    $selected = @($selected | Where-Object { $_ -notin 'claude','codex','dsh' })
}

function Set-SkillJunction([string] $linkPath, [string] $targetPath) {
    if (Test-Path -LiteralPath $linkPath) {
        $item = Get-Item -LiteralPath $linkPath -Force
        if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
            [System.IO.Directory]::Delete($linkPath, $false)
        } elseif ($Force) {
            Remove-Item -LiteralPath $linkPath -Recurse -Force
        } else {
            throw "$linkPath already exists; pass -Force to replace it"
        }
    }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $linkPath) | Out-Null
    New-Item -ItemType Junction -Path $linkPath -Target $targetPath | Out-Null
}

foreach ($agent in $selected) {
    $dest = $agentTargets[$agent]
    Set-SkillJunction $dest $repo
    Write-Host "[$agent] $dest -> $repo"
}
