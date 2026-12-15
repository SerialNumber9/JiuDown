#requires -Version 5.1
param(
    [string] $Repo = (Split-Path -Parent $PSScriptRoot),
    [string[]] $Agents = @('auto'),
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
$name = 'jiudown'
$repo = (Resolve-Path -LiteralPath $Repo).Path
if (-not (Test-Path -LiteralPath (Join-Path $repo 'SKILL.md'))) {
    throw "Not a skill directory: $repo"
}

$canonical = Join-Path $env:USERPROFILE ".agents\skills\$name"

$agentHomes = [ordered]@{
    'antigravity' = Join-Path $env:USERPROFILE ".gemini\antigravity"
    'claude'      = Join-Path $env:USERPROFILE ".claude"
    'codex'       = Join-Path $env:USERPROFILE ".codex"
    'dsh'         = Join-Path $env:USERPROFILE ".dsh"
    'cursor'      = Join-Path $env:USERPROFILE ".cursor"
    'gemini'      = Join-Path $env:USERPROFILE ".gemini"
}

$agentTargets = [ordered]@{}
foreach ($k in $agentHomes.Keys) {
    $agentTargets[$k] = Join-Path $agentHomes[$k] "skills\$name"
}

$selected = @()
foreach ($entry in $Agents) {
    foreach ($part in ($entry -split ',')) {
        $key = $part.Trim().ToLowerInvariant()
        if ($key -eq 'auto') {
            foreach ($k in $agentHomes.Keys) {
                if ((Test-Path -LiteralPath $agentHomes[$k]) -and ($selected -notcontains $k)) {
                    $selected += $k
                }
            }
        } elseif ($key -eq 'all') {
            $selected = @($agentTargets.Keys)
            break
        } elseif ($agentTargets.Contains($key)) {
            if ($selected -notcontains $key) { $selected += $key }
        } elseif ($key) {
            throw "Unknown agent target '$key'. Supported: auto, all, $($agentTargets.Keys -join ', ')"
        }
    }
}

# Explicit Codex/dsh installs share the release runtime and never replace a shared link.
if ($selected.Count -and !($selected | Where-Object { $_ -notin 'codex','dsh' })) {
    & (Join-Path $repo 'tools/install-skill-fast.ps1') -Agents $selected
    return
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
