#requires -Version 5.1
<#
.SYNOPSIS
    Builds the prebuilt JiuDown Agent Skill bundle for Windows x64.

.DESCRIPTION
    Produces dist\JiuDown-skill-windows-x64.zip containing everything a dsh
    (or any other supported agent) needs to use the skill right away:
    SKILL.md, references, scripts, source, jiudown-skill.exe and the runtime
    bin\ directory.

    A user can then install the skill with install-skill-fast.ps1: one
    download and one Expand-Archive, with no git clone, no Rust toolchain,
    and no cargo build.

    -Lite produces JiuDown-skill-windows-x64-lite.zip with only the static
    page scraper (jiudown-scrape.exe); that is enough for read/fetch and is
    about half the download size. The full bundle adds yt-dlp/FFmpeg/BT.
#>
param(
    [string] $Project = (Split-Path -Parent $PSScriptRoot),
    [string] $Out = '',
    [string] $SkillExe = '',
    [string] $BinDir = '',
    [switch] $SkipBuild,
    [switch] $Lite
)

$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath $Project).Path
if (-not $Out) { $Out = Join-Path $project 'dist' }
$out = [System.IO.Path]::GetFullPath($Out)
$skill = Join-Path $project 'skills\jiudown'

if (-not (Test-Path -LiteralPath (Join-Path $skill 'SKILL.md'))) { throw "Not a skill directory: $skill" }

if (-not $SkillExe) {
    $candidates = @(
        (Join-Path $skill 'target\release\jiudown-skill.exe'),
        (Join-Path $project 'target\release\jiudown-skill.exe')
    )
    $SkillExe = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
}
if (-not $SkillExe -and -not $SkipBuild) {
    Write-Host 'Building jiudown-skill ...'
    & cargo build --locked --release --manifest-path (Join-Path $skill 'Cargo.toml') --config profile.release.lto=false --config profile.release.codegen-units=16
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed: $LASTEXITCODE" }
    $SkillExe = Join-Path $skill 'target\release\jiudown-skill.exe'
}
if (-not $SkillExe -or -not (Test-Path -LiteralPath $SkillExe)) { throw 'jiudown-skill.exe not found' }

if (-not $BinDir) {
    $candidates = @(
        (Join-Path $skill 'bin'),
        (Join-Path $project 'target\release\bin'),
        (Join-Path $project 'target\debug\bin'),
        (Join-Path $env:LOCALAPPDATA 'JiuDown\bin'),
        (Join-Path $project 'bin')
    )
    foreach ($candidate in $candidates) {
        if ((Test-Path -LiteralPath (Join-Path $candidate 'yt-dlp.exe')) -and
            (Test-Path -LiteralPath (Join-Path $candidate 'jiudown-scrape.exe')) -and
            (Test-Path -LiteralPath (Join-Path $candidate 'jiudown-bt.exe'))) {
            $BinDir = $candidate
            break
        }
    }
}
if (-not $BinDir) { throw 'Complete runtime bin not found (yt-dlp.exe, ffmpeg.exe, ffprobe.exe, jiudown-scrape.exe, jiudown-bt.exe required)' }
foreach ($name in @('yt-dlp.exe', 'ffmpeg.exe', 'ffprobe.exe', 'jiudown-scrape.exe', 'jiudown-bt.exe')) {
    if (-not (Test-Path -LiteralPath (Join-Path $BinDir $name))) { throw "Runtime is missing $name" }
}

$staging = Join-Path $project ("TEMP\skill-bundle-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $staging | Out-Null
try {
    Get-ChildItem -LiteralPath $skill -Force | Where-Object { $_.Name -notin @('target', 'bin', 'data', 'logs') } |
        ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $staging $_.Name) -Recurse -Force }
    Copy-Item -LiteralPath $SkillExe -Destination (Join-Path $staging 'jiudown-skill.exe') -Force
    New-Item -ItemType Directory -Force -Path (Join-Path $staging 'bin') | Out-Null
    $binNames = if ($Lite) { @('jiudown-scrape.exe', 'Scrapling-LICENSE.txt', 'Scrapling-DEPENDENCIES.txt') } else { $null }
    Get-ChildItem -LiteralPath $BinDir -File | Where-Object { -not $binNames -or $_.Name -in $binNames } | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path (Join-Path $staging 'bin') $_.Name) -Force
    }

    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $zipName = if ($Lite) { 'JiuDown-skill-windows-x64-lite.zip' } else { 'JiuDown-skill-windows-x64.zip' }
    $zip = Join-Path $out $zipName
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
    $started = Get-Date
    Compress-Archive -Path (Join-Path $staging '*') -DestinationPath $zip -CompressionLevel Optimal
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    [System.IO.File]::WriteAllText("$zip.sha256", "$hash  $zipName`n")
    Write-Host ("Skill bundle: {0} ({1:N1} MB, {2:N1}s)" -f $zip, ((Get-Item -LiteralPath $zip).Length / 1MB), ((Get-Date) - $started).TotalSeconds)
    Write-Host "SHA256: $hash"
} finally {
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
}
