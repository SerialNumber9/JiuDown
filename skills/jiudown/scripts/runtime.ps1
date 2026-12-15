#requires -Version 5.1
param([ValidateSet('core','scrape','bt','media','project')] [string] $Component = 'core')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$manifest = Get-Content -Raw -LiteralPath "$PSScriptRoot\runtime.json" | ConvertFrom-Json
$cache = if ($env:JIUDOWN_CACHE) { $env:JIUDOWN_CACHE } else { Join-Path $env:LOCALAPPDATA 'JiuDown\skill' }
$root = Join-Path $cache $manifest.tag
$bin = Join-Path $root 'bin'
[IO.Directory]::CreateDirectory($bin) | Out-Null

function Test-Digest($File, $Digest) {
    if (![IO.File]::Exists($File)) { return $false }
    $hash = [Security.Cryptography.SHA256]::Create()
    $stream = [IO.File]::OpenRead($File)
    try { return [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '') -eq $Digest }
    finally { $stream.Dispose(); $hash.Dispose() }
}

# GitHub Release assets support range requests. Keep complete chunks across
# retries and verify the whole archive against the in-repository digest.
function Get-Ranges($Curl, $Asset, $File) {
    $parts = Join-Path $root ($Asset.sha256 + '.parts')
    [IO.Directory]::CreateDirectory($parts) | Out-Null
    $width = 4MB
    $count = [int][Math]::Ceiling($Asset.size / $width)
    for ($round = 0; $round -lt 4; $round++) {
        $requests = @()
        for ($i = 0; $i -lt $count; $i++) {
            $part = Join-Path $parts "$i.part"
            $start = $width * $i
            $end = [Math]::Min([int]$Asset.size, [int]($start + $width)) - 1
            if ([IO.File]::Exists($part) -and ([IO.FileInfo]$part).Length -eq ($end - $start + 1)) { continue }
            if ($round -eq 3) { throw "Incomplete download: $($Asset.id), retry to resume" }
            if ($requests.Count) { $requests += '--next' }
            $requests += @('-fsSL','--proto','=https','--max-time','90','--connect-timeout','15',
                           '--speed-limit','1024','--speed-time','20','--range',"$start-$end",'-o',$part,$Asset.url)
        }
        if (!$requests.Count) { break }
        & $Curl -q --parallel --parallel-max 6 @requests
    }
    $out = [IO.File]::Create($File)
    try {
        for ($i = 0; $i -lt $count; $i++) {
            $stream = [IO.File]::OpenRead((Join-Path $parts "$i.part"))
            try { $stream.CopyTo($out) } finally { $stream.Dispose() }
        }
    } finally { $out.Dispose() }
    [IO.Directory]::Delete($parts, $true)
}

function Get-Asset($Asset, $File) {
    $name = [IO.Path]::GetFileName($Asset.url)
    if ($env:JIUDOWN_ASSETS) {
        [IO.File]::Copy((Join-Path $env:JIUDOWN_ASSETS $name), $File)
    } else {
        $curl = Join-Path $env:SystemRoot 'System32\curl.exe'
        $partial = Join-Path $root "$name.part"
        if ($Asset.size -gt 8MB -and [IO.File]::Exists($curl) -and
            ((& $curl -q --version | Select-Object -First 1) -match '^curl (\d+\.\d+\.\d+)') -and
            [version]$Matches[1] -ge [version]'7.66.0') {
            Get-Ranges $curl $Asset $File
        } elseif ([IO.File]::Exists($curl)) {
            # A failed request leaves a resumable partial, never a runnable binary.
            foreach ($attempt in 1..3) {
                & $curl -q -fsSL --proto '=https' --connect-timeout 12 --max-time 360 --speed-limit 1024 --speed-time 20 -C - -o $partial $Asset.url
                if ($LASTEXITCODE -eq 0) { break }
                if ($LASTEXITCODE -in 33,36) { [IO.File]::Delete($partial) }
            }
            if ($LASTEXITCODE -ne 0) { throw "Download failed: $name" }
            [IO.File]::Move($partial, $File)
        } else {
            Invoke-WebRequest -UseBasicParsing -Uri $Asset.url -OutFile $File -TimeoutSec 600
        }
    }
    if (-not (Test-Digest $File $Asset.sha256)) { throw "SHA256 mismatch: $name" }
}

function Install-Asset($Asset) {
    $dest = if ($Asset.id -in 'core','project') { $root } else { $bin }
    $files = $Asset.files.PSObject.Properties
    $missing = @($files | Where-Object { -not (Test-Digest (Join-Path $dest $_.Name) $_.Value) })
    if (!$missing.Count) { return }
    $stage = Join-Path $root ([guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stage) | Out-Null
    try {
        $package = Join-Path $stage 'package'
        Get-Asset $Asset $package
        if ($Asset.url.EndsWith('.zip')) {
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $zip = [IO.Compression.ZipFile]::OpenRead($package)
            try {
                foreach ($entry in $zip.Entries) {
                    if ($entry.Name -and $entry.Name -in $files.Name) {
                        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stage $entry.Name))
                    }
                }
            } finally { $zip.Dispose() }
        } else {
            [IO.File]::Move($package, (Join-Path $stage 'yt-dlp.exe'))
        }
        foreach ($file in $missing) {
            if (!(Test-Digest (Join-Path $stage $file.Name) $file.Value)) { throw "Invalid payload: $($file.Name)" }
        }
        foreach ($file in $missing) {
            $target = Join-Path $dest $file.Name
            $source = Join-Path $stage $file.Name
            if ([IO.File]::Exists($target)) {
                [IO.File]::Replace($source, $target, (Join-Path $stage 'previous'))
                [IO.File]::Delete((Join-Path $stage 'previous'))
            }
            else { [IO.File]::Move($source, $target) }
        }
    } finally { [IO.Directory]::Delete($stage, $true) }
}

# Serialize independent agents sharing this cache, including interrupted installs.
$sha = [Security.Cryptography.SHA256]::Create()
try { $key = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($root.ToUpperInvariant()))) }
finally { $sha.Dispose() }
$lock = [Threading.Mutex]::new($false, "Local\JiuDown-$key-$Component")
try {
    try { $held = $lock.WaitOne([TimeSpan]::FromMinutes(20)) }
    catch [Threading.AbandonedMutexException] { $held = $true }
    if (!$held) { throw "Timed out waiting for $Component" }
    $assets = @($manifest.assets | Where-Object { $_.group -eq $Component })
    if (!$assets.Count) { throw "Missing manifest entry: $Component" }
    foreach ($asset in $assets) { Install-Asset $asset }
    if ($Component -eq 'core') { Join-Path $root 'jiudown-skill.exe' }
} finally {
    if ($held) { $lock.ReleaseMutex() }
    $lock.Dispose()
}
