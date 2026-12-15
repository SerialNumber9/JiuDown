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

if ($Agents.Count -eq 1 -and $Agents[0] -eq 'auto') {
    . (Join-Path $PSScriptRoot 'resolve-agent.ps1')
    $Agents = @(Get-JiuDownCaller)
}

$agentHomes = [ordered]@{
    'antigravity' = Join-Path $env:USERPROFILE ".gemini\antigravity"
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

function Copy-SkillDirectory([string] $destPath, [string] $sourcePath) {
    if (Test-Path -LiteralPath $destPath) {
        $item = Get-Item -LiteralPath $destPath -Force
        if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
            [System.IO.Directory]::Delete($destPath, $false)
        } elseif ($Force) {
            Remove-Item -LiteralPath $destPath -Recurse -Force
        } else {
            throw "$destPath already exists; pass -Force to replace it"
        }
    }
    New-Item -ItemType Directory -Force -Path $destPath | Out-Null
    foreach ($entry in @('SKILL.md', 'LICENSES.md', 'README.md', 'references', 'scripts', 'tools')) {
        $src = Join-Path $sourcePath $entry
        if (Test-Path -LiteralPath $src) {
            Copy-Item -Recurse -Force -Path $src -Destination $destPath
        }
    }
}

foreach ($agent in $selected) {
    $dest = $agentTargets[$agent]
    if ($agent -eq 'antigravity') {
        # Antigravity's Windows skill scanner skips NTFS junctions; install as a real directory.
        Copy-SkillDirectory $dest $repo
        Write-Host "[$agent] $dest (copied from $repo)"
    } else {
        Set-SkillJunction $dest $repo
        Write-Host "[$agent] $dest -> $repo"
    }
}
