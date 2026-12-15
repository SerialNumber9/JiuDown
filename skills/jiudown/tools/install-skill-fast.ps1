#requires -Version 5.1
<#
.SYNOPSIS
    Fast install of the JiuDown Agent Skill from a GitHub Release bundle.

.DESCRIPTION
    Downloads JiuDown-skill-windows-x64.zip from GitHub Releases, extracts it
    to ~/.agents/skills/jiudown and links the selected agent skill directories
    to it (default: dsh only).

    This is the fast path: one HTTP request and one Expand-Archive. It needs
    no git clone, no Rust toolchain, no cargo build and no runtime setup,
    because the bundle already contains jiudown-skill.exe and bin\.
#>
param(
    [string] $RepoSlug = 'SerialNumber9/JiuDown',
    [string] $Version = 'latest',
    [string[]] $Agents = @('dsh'),
    [string] $BundleUrl = '',
    [string] $BundlePath = '',
    [switch] $Lite,
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
$name = 'jiudown'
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
        if ($key -eq 'all') { $selected = @($agentTargets.Keys); break }
        elseif ($agentTargets.Contains($key)) { if ($selected -notcontains $key) { $selected += $key } }
        elseif ($key) { throw "Unknown agent target '$key'. Supported: all, $($agentTargets.Keys -join ', ')" }
    }
}

if ($BundlePath) {
    $zip = (Resolve-Path -LiteralPath $BundlePath).Path
} else {
    $asset = if ($Lite) { 'JiuDown-skill-windows-x64-lite.zip' } else { 'JiuDown-skill-windows-x64.zip' }
    if ($BundleUrl) { $url = $BundleUrl }
    elseif ($Version -eq 'latest') { $url = "https://github.com/$RepoSlug/releases/latest/download/$asset" }
    else { $url = "https://github.com/$RepoSlug/releases/download/$Version/$asset" }
    $zip = Join-Path $env:TEMP ("jiudown-skill-windows-x64-" + [guid]::NewGuid().ToString('N') + ".zip")
    Write-Host "Downloading $url"
    $ProgressPreference = 'SilentlyContinue'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
}

$extract = Join-Path $env:TEMP ("jiudown-skill-extract-" + [guid]::NewGuid().ToString('N'))
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $extract)
    foreach ($required in @('SKILL.md', 'jiudown-skill.exe', 'bin\jiudown-scrape.exe')) {
        if (-not (Test-Path -LiteralPath (Join-Path $extract $required))) { throw "Bundle is missing $required" }
    }
    if (Test-Path -LiteralPath $canonical) {
        $item = Get-Item -LiteralPath $canonical -Force
        if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
            [System.IO.Directory]::Delete($canonical, $false)
        } elseif ($Force) {
            Remove-Item -LiteralPath $canonical -Recurse -Force
        } else {
            throw "$canonical already exists; pass -Force to replace it"
        }
    }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $canonical) | Out-Null
    Move-Item -LiteralPath $extract -Destination $canonical
} finally {
    if (Test-Path -LiteralPath $extract) { Remove-Item -LiteralPath $extract -Recurse -Force }
    if (-not $BundlePath -and (Test-Path -LiteralPath $zip)) { Remove-Item -LiteralPath $zip -Force }
}
Write-Host "Skill: $canonical"

foreach ($agent in $selected) {
    $dest = $agentTargets[$agent]
    if (Test-Path -LiteralPath $dest) {
        $item = Get-Item -LiteralPath $dest -Force
        if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
            [System.IO.Directory]::Delete($dest, $false)
        } elseif ($Force) {
            Remove-Item -LiteralPath $dest -Recurse -Force
        } else {
            throw "$dest already exists; pass -Force to replace it"
        }
    }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $dest) | Out-Null
    New-Item -ItemType Junction -Path $dest -Target $canonical | Out-Null
    Write-Host "[$agent] $dest -> $canonical"
}
