#requires -Version 5.1
param(
    [string] $Repo = (Split-Path -Parent $PSScriptRoot),
    [string[]] $Agents = @('all'),
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
$name = 'jiudown'
$repo = (Resolve-Path -LiteralPath $Repo).Path
if (-not (Test-Path -LiteralPath (Join-Path $repo 'SKILL.md'))) {
    throw "Not a skill directory: $repo"
}

$canonical = Join-Path $env:USERPROFILE ".agents\skills\$name"

$agentTargets = [ordered]@{
    'antigravity' = Join-Path $env:USERPROFILE ".gemini\antigravity\skills\$name"
    'claude'      = Join-Path $env:USERPROFILE ".claude\skills\$name"
    'codex'       = Join-Path $env:USERPROFILE ".codex\skills\$name"
    'dsh'         = Join-Path $env:USERPROFILE ".dsh\skills\$name"
    'cursor'      = Join-Path $env:USERPROFILE ".cursor\skills\$name"
    'gemini'      = Join-Path $env:USERPROFILE ".gemini\skills\$name"
}

$selected = @()
foreach ($entry in $Agents) {
    foreach ($part in ($entry -split ',')) {
        $key = $part.Trim().ToLowerInvariant()
        if ($key -eq 'all') {
            $selected = @($agentTargets.Keys)
            break
        } elseif ($agentTargets.Contains($key)) {
            if ($selected -notcontains $key) { $selected += $key }
        } elseif ($key) {
            throw "Unknown agent target '$key'. Supported: all, $($agentTargets.Keys -join ', ')"
        }
    }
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

Set-SkillJunction $canonical $repo
Write-Host "Canonical skill: $canonical -> $repo"

foreach ($agent in $selected) {
    $dest = $agentTargets[$agent]
    Set-SkillJunction $dest $canonical
    Write-Host "[$agent] $dest -> $canonical"
}

$cli = Join-Path $repo 'jiudown-skill.exe'
if (-not (Test-Path -LiteralPath $cli)) {
    Write-Host 'No prebuilt jiudown-skill.exe in this source skill directory.'
    Write-Host 'For the fast prebuilt install run tools\install-skill-fast.ps1, or build with: cargo build --locked --release (from this directory).'
}
