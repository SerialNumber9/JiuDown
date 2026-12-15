#requires -Version 5.1
param(
    [string] $RepoSlug = 'SerialNumber9/JiuDown',
    [string] $Version = 'latest',
    [ValidateSet('dsh')] [string] $Agents = 'dsh',
    [string] $BundlePath,
    [ValidatePattern('^[a-fA-F0-9]{64}$')] [string] $Sha256,
    [switch] $Lite
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$parent = Join-Path $env:USERPROFILE '.dsh\skills'
$dest = Join-Path $parent 'jiudown'
if (Get-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue) {
    throw "Existing skill left intact: $dest. Move it aside before installing."
}
[IO.Directory]::CreateDirectory($parent) | Out-Null
$id = [guid]::NewGuid().ToString('N')
# Extract on the same volume. Publish only after verification.
$stage = Join-Path $parent ".jiudown-$id"
$download = Join-Path $parent ".jiudown-$id.zip"
$asset = if ($Lite) { 'JiuDown-skill-windows-x64-lite.zip' } else { 'JiuDown-skill-windows-x64.zip' }
Add-Type -AssemblyName System.IO.Compression.FileSystem
try {
    if ($BundlePath) {
        $zip = (Resolve-Path -LiteralPath $BundlePath).Path
        if (-not $Sha256) { $Sha256 = ((Get-Content -LiteralPath "$zip.sha256" -First 1) -split '\s+')[0] }
    } else {
        $release = if ($Version -eq 'latest') { 'latest/download' } else { "download/$Version" }
        $url = "https://github.com/$RepoSlug/releases/$release/$asset"
        if (-not $Sha256) {
            $checksum = Invoke-WebRequest -Uri "$url.sha256" -UseBasicParsing -TimeoutSec 30
            $Sha256 = ([Text.Encoding]::ASCII.GetString($checksum.RawContentStream.ToArray()) -split '\s+')[0]
        }
        $zip = $download
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing -TimeoutSec 600
    }
    if (-not $Sha256 -or (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $Sha256) {
        throw 'Bundle SHA256 mismatch'
    }
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $stage)
    $required = @('SKILL.md', 'scripts\jiudown.ps1', 'jiudown-skill.exe', 'bin\jiudown-scrape.exe')
    if (-not $Lite) {
        $required += @('bin\yt-dlp.exe', 'bin\ffmpeg.exe', 'bin\ffprobe.exe', 'bin\jiudown-bt.exe')
    }
    foreach ($file in $required) {
        if (-not [IO.File]::Exists((Join-Path $stage $file))) { throw "Bundle is missing $file" }
    }
    [IO.Directory]::Move($stage, $dest)
    Write-Host "Installed dsh skill: $dest"
} finally {
    if ([IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage, $true) }
    if ([IO.File]::Exists($download)) { [IO.File]::Delete($download) }
}
