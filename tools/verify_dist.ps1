param(
    [Parameter(Mandatory = $true)]
    [string] $Out,
    [switch] $IncludeScrapling
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
$root = (Resolve-Path -LiteralPath $Out).Path
$checksums = Get-Content -LiteralPath (Join-Path $root 'SHA256SUMS.txt') -Encoding UTF8
$executables = @(Get-ChildItem -LiteralPath $root -File -Filter 'JiuDown-*.exe')
if ($executables.Count -ne 2) { throw "Expected two JiuDown distribution executables in $root" }
$payloadHashes = @()
foreach ($exe in $executables) {
    $fileHash = (Get-FileHash -LiteralPath $exe.FullName -Algorithm SHA256).Hash
    if ("$fileHash  $($exe.Name)" -notin $checksums) {
        throw "Manifest does not match $($exe.Name)"
    }
    $assembly = [System.Reflection.Assembly]::LoadFile($exe.FullName)
    $payload = $assembly.GetManifestResourceStream('payload.zip')
    $mapping = $null
    if ($null -eq $payload) {
        $lengthStream = $assembly.GetManifestResourceStream('payload-length.txt')
        if ($null -eq $lengthStream -or $exe.Name -notlike 'JiuDown-v*-windows-x64-Portable.exe' -and $exe.Name -ne 'JiuDown-便携版.exe') {
            throw "Missing payload in $($exe.Name)"
        }
        $reader = [IO.StreamReader]::new($lengthStream)
        try {
            $length = [long] $reader.ReadToEnd().Trim()
        } finally {
            $reader.Dispose()
        }
        if ($length -le 0 -or $length -ge $exe.Length) { throw 'Invalid portable payload length' }
        $mapping = [IO.MemoryMappedFiles.MemoryMappedFile]::CreateFromFile(
            $exe.FullName, [IO.FileMode]::Open, [NullString]::Value, 0, [IO.MemoryMappedFiles.MemoryMappedFileAccess]::Read)
        $payload = $mapping.CreateViewStream(
            $exe.Length - $length, $length, [IO.MemoryMappedFiles.MemoryMappedFileAccess]::Read)
    }
    $hasher = [System.Security.Cryptography.SHA256]::Create()
    try {
        $payloadHashes += ([BitConverter]::ToString($hasher.ComputeHash($payload))).Replace('-', '')
        $payload.Position = 0
        $zip = [IO.Compression.ZipArchive]::new($payload, [IO.Compression.ZipArchiveMode]::Read, $true)
        try {
            $paths = @($zip.Entries | ForEach-Object { $_.FullName.Replace('\','/') })
            foreach ($name in @(
                'JiuDown.exe', 'app.ico', 'version.txt', 'runtime.json',
                'bin/jiudown-bt.exe', 'bin/anacrolix-torrent-LICENSE.txt',
                'bin/yt-dlp.exe', 'bin/ffmpeg.exe', 'bin/ffprobe.exe'
            )) {
                if ($name -notin $paths) { throw "Missing $name in $($exe.Name)" }
            }
            foreach ($optional in @('bin/jiudown-scrape.exe', 'bin/Scrapling-LICENSE.txt', 'bin/Scrapling-DEPENDENCIES.txt')) {
                if (($optional -in $paths) -ne $IncludeScrapling.IsPresent) {
                    throw "Unexpected optional component state for $optional in $($exe.Name)"
                }
            }
            $reader = [IO.StreamReader]::new($zip.GetEntry('runtime.json').Open())
            try { $runtime = ConvertFrom-Json -InputObject $reader.ReadToEnd() }
            finally { $reader.Dispose() }
            $componentEntries = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
            $expectedGroups = [ordered]@{
                extractor = @('yt-dlp.exe'); ffmpeg = @('ffmpeg.exe', 'ffprobe.exe'); torrent = @('jiudown-bt.exe')
            }
            if ($IncludeScrapling) { $expectedGroups['scrape'] = @('jiudown-scrape.exe') }
            if (@($runtime.PSObject.Properties).Count -ne $expectedGroups.Count) { throw 'Unexpected runtime groups' }
            foreach ($group in $expectedGroups.Keys) {
                $component = $runtime.PSObject.Properties[$group].Value
                if ($component.key -cnotmatch '^[0-9a-f]{64}$') { throw "Invalid runtime key for $group" }
                $memberNames = @($component.files | ForEach-Object { $_.name })
                foreach ($name in $expectedGroups[$group]) {
                    if ($name -notin $memberNames) { throw "Runtime index lacks $name" }
                }
                foreach ($member in $component.files) {
                    $name = "bin/$($member.name)"
                    $entry = $zip.GetEntry($name)
                    if ($null -eq $entry -or !$componentEntries.Add($name) -or $entry.Length -ne $member.size) {
                        throw "Invalid runtime entry $name"
                    }
                    $stream = $entry.Open()
                    try {
                        $hash = ([BitConverter]::ToString($hasher.ComputeHash($stream))).Replace('-', '')
                        if ($hash -ne $member.sha256) { throw "Invalid SHA256 for $name" }
                    } finally {
                        $stream.Dispose()
                    }
                }
            }
            if ($componentEntries.Count -ne @($paths | Where-Object { $_ -like 'bin/*' }).Count) {
                throw 'Runtime index does not cover all embedded tools'
            }
        } finally {
            $zip.Dispose()
        }
    } finally {
        $hasher.Dispose()
        $payload.Dispose()
        if ($null -ne $mapping) { $mapping.Dispose() }
    }
    Write-Output "$($exe.Name)  $($exe.Length) bytes  SHA256 $fileHash"
}
if ($payloadHashes[0] -ne $payloadHashes[1]) { throw 'Installer and portable EXE have different payloads' }
Write-Output "Verified shared payload SHA256 $($payloadHashes[0])"
