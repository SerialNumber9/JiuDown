#requires -Version 5.1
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

if (-not $SkillExe -and $SkipBuild) {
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

$required = @('jiudown-scrape.exe')
if (-not $Lite) { $required += @('yt-dlp.exe', 'ffmpeg.exe', 'ffprobe.exe', 'jiudown-bt.exe') }
if (-not $BinDir) { $BinDir = Join-Path $skill 'bin' }
foreach ($name in $required) {
    if (-not [IO.File]::Exists((Join-Path $BinDir $name))) { throw "Runtime is missing $name in $BinDir" }
}

$staging = Join-Path $project ("TEMP\skill-bundle-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $staging | Out-Null
try {
    # Keep local settings, cookies and build artifacts out of the archive.
    foreach ($name in @('SKILL.md', 'LICENSES.md', 'README.md', 'references', 'scripts')) {
        Copy-Item -LiteralPath (Join-Path $skill $name) -Destination $staging -Recurse
    }
    Copy-Item -LiteralPath $SkillExe -Destination (Join-Path $staging 'jiudown-skill.exe') -Force
    New-Item -ItemType Directory -Force -Path (Join-Path $staging 'bin') | Out-Null
    Get-ChildItem -LiteralPath $BinDir -File | Where-Object {
        $_.Name -in $required -or $_.Name -match '(LICENSE|DEPENDENCIES|SOURCE|NOTICE).*\.txt$' -or
            (-not $Lite -and $_.Name -match '^(avcodec|avdevice|avfilter|avformat|avutil|swresample|swscale|postproc)-\d+\.dll$')
    } | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $staging 'bin')
    }

    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $zipName = if ($Lite) { 'JiuDown-skill-windows-x64-lite.zip' } else { 'JiuDown-skill-windows-x64.zip' }
    $zip = Join-Path $out $zipName
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
    $started = Get-Date
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [IO.Compression.ZipFile]::CreateFromDirectory($staging, $zip)
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    [System.IO.File]::WriteAllText("$zip.sha256", "$hash  $zipName`n")
    Write-Host ("Skill bundle: {0} ({1:N1} MB, {2:N1}s)" -f $zip, ((Get-Item -LiteralPath $zip).Length / 1MB), ((Get-Date) - $started).TotalSeconds)
    Write-Host "SHA256: $hash"
} finally {
    if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
}
