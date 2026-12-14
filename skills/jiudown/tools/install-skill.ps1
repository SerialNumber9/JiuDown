#requires -Version 5.1
param([string] $Repo = 'D:\AI\JiuDown-Skill', [switch] $Force)

$ErrorActionPreference = 'Stop'
$name = 'jiudown'
$target = Join-Path $env:USERPROFILE ".agents\skills\$name"
$link = Join-Path $env:USERPROFILE ".claude\skills\$name"
$repo = (Resolve-Path -LiteralPath $Repo).Path
if (-not (Test-Path -LiteralPath (Join-Path $repo 'SKILL.md'))) { throw "Not a skill repo: $repo" }

foreach ($path in @($link, $target)) {
    if (Test-Path -LiteralPath $path) {
        $item = Get-Item -LiteralPath $path -Force
        if ($item.LinkType -eq 'Junction' -or $item.LinkType -eq 'SymbolicLink') {
            [System.IO.Directory]::Delete($path, $false)
        } elseif ($Force) {
            Remove-Item -LiteralPath $path -Recurse -Force
        } else {
            throw "$path already exists; pass -Force to replace it"
        }
    }
}
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $link) | Out-Null
New-Item -ItemType Junction -Path $target -Target $repo | Out-Null
New-Item -ItemType Junction -Path $link -Target $target | Out-Null
Write-Host "Skill: $target -> $repo"
Write-Host "Claude discovery: $link -> $target"
