param(
    [string] $Project = (Split-Path -Parent $PSScriptRoot),
    [string] $Out = (Join-Path $Project 'dist'),
    [string] $Go = '',
    [string] $Version = '',
    [switch] $IncludeScrapling
)

$ErrorActionPreference = 'Stop'
if (!$Version) { $Version = (Get-Content -Raw -LiteralPath (Join-Path $Project 'package.json') | ConvertFrom-Json).version }
$project = (Resolve-Path -LiteralPath $Project).Path
$out = [System.IO.Path]::GetFullPath($Out)
$temp = Join-Path $project 'TEMP\dist-build'
$payload = Join-Path $temp 'payload.zip'
$payloadDir = Join-Path $temp 'payload'
$ref = 'C:\Program Files (x86)\Reference Assemblies\Microsoft\Framework\.NETFramework\v4.8.1'
$csc = 'C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe'

if (-not (Test-Path -LiteralPath $csc)) { throw "缺少 C# 编译器：$csc" }
if (-not (Test-Path -LiteralPath $ref)) { throw "缺少 .NET Framework 参考程序集：$ref" }

function Remove-OutputItem([string] $path) {
    $full = [System.IO.Path]::GetFullPath($path)
    $root = [System.IO.Path]::GetFullPath($out).TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
    if (-not $full.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "拒绝清理 dist 之外的路径：$full"
    }
    if (Test-Path -LiteralPath $full) {
        Remove-Item -LiteralPath $full -Recurse -Force
    }
}

foreach ($name in @('JiuDown.exe', 'app.ico', 'portable.txt', 'bin', 'data\payload.zip', 'data\version.txt')) {
    Remove-OutputItem (Join-Path $out $name)
}

Write-Host '构建 Release 程序…'
& cargo build --locked --release --manifest-path (Join-Path $project 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "cargo build 失败：$LASTEXITCODE" }

$releaseExe = Join-Path $project 'target\release\jiudown.exe'
$runtimeCandidates = @(
    (Join-Path $project 'target\release\bin'),
    (Join-Path $project 'target\debug\bin'),
    (Join-Path $env:LOCALAPPDATA 'JiuDown\bin'),
    (Join-Path $project 'bin')
)
$runtimeBin = $runtimeCandidates | Where-Object {
    (Test-Path -LiteralPath (Join-Path $_ 'yt-dlp.exe')) -and
    (Test-Path -LiteralPath (Join-Path $_ 'ffmpeg.exe'))
} | Select-Object -First 1
if (-not $runtimeBin) { throw "找不到下载核心运行库；请先运行一次 JiuDown 完成组件安装。" }
$icon = Join-Path $project 'resources\app.ico'
foreach ($required in @($releaseExe, $icon)) {
    if (-not (Test-Path -LiteralPath $required)) { throw "缺少构建文件：$required" }
}

$workspacePrefix = $project.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not [System.IO.Path]::GetFullPath($temp).StartsWith($workspacePrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "构建临时目录必须位于项目内：$temp"
}
if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp -Recurse -Force }
New-Item -ItemType Directory -Force -Path $payloadDir, (Join-Path $payloadDir 'bin'), $out | Out-Null
Copy-Item -LiteralPath $releaseExe -Destination (Join-Path $payloadDir 'JiuDown.exe')
Copy-Item -LiteralPath $icon -Destination (Join-Path $payloadDir 'app.ico')
Set-Content -LiteralPath (Join-Path $payloadDir 'version.txt') -Value ([Guid]::NewGuid().ToString('N')) -Encoding ASCII
Get-ChildItem -LiteralPath $runtimeBin -File | Where-Object {
    $_.Extension -in '.exe', '.dll' -and $_.Name -notin 'ffplay.exe', 'jiudown-scrape.exe'
} | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path (Join-Path $payloadDir 'bin') $_.Name)
}

if (-not $Go) {
    $localGo = Join-Path $project 'TEMP\go-toolchain\go\bin\go.exe'
    $Go = if (Test-Path -LiteralPath $localGo) { $localGo } else { 'go.exe' }
}
$workerModule = Join-Path $project 'tools\bt-worker'
$workerBin = Join-Path $payloadDir 'bin'
if ($IncludeScrapling) {
    Write-Host '构建可选 Scrapling 抓取组件…'
    & (Join-Path $project 'tools\build_scrape.ps1') -Project $project -Out $workerBin
    if ($LASTEXITCODE -ne 0) { throw 'Scrapling 组件构建失败' }
}
Write-Host '构建 BitTorrent 下载组件…'
Push-Location -LiteralPath $workerModule
try {
    $env:CGO_ENABLED = '0'
    $env:GOOS = 'windows'
    $env:GOARCH = 'amd64'
    & $Go build -mod=readonly -trimpath -ldflags '-s -w' -o (Join-Path $workerBin 'jiudown-bt.exe') .
    if ($LASTEXITCODE -ne 0) { throw "BT 组件构建失败：$LASTEXITCODE" }
    $upstream = & $Go list -m -f '{{.Dir}}' github.com/anacrolix/torrent
    if ($LASTEXITCODE -ne 0 -or -not $upstream) { throw '找不到 BitTorrent 组件许可' }
    Copy-Item -LiteralPath (Join-Path $upstream 'LICENSE') -Destination (Join-Path $workerBin 'anacrolix-torrent-LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $workerModule 'UPSTREAM.txt') -Destination (Join-Path $workerBin 'anacrolix-torrent-SOURCE.txt')
} finally {
    Pop-Location
}

Write-Host '生成组件索引和 payload.zip…'
$componentFiles = [ordered]@{ extractor = @(); ffmpeg = @(); torrent = @(); scrape = @() }
$utf8 = [Text.UTF8Encoding]::new($false)
foreach ($entry in Get-ChildItem -LiteralPath $workerBin -File | Sort-Object Name) {
    $group = switch -Regex ($entry.Name) {
        '^yt-dlp\.exe$' { 'extractor'; break }
        '^(jiudown-bt\.exe|anacrolix-)' { 'torrent'; break }
        '^(jiudown-scrape\.exe|Scrapling-)' { 'scrape'; break }
        default { 'ffmpeg' }
    }
    $componentFiles[$group] += [ordered]@{
        name = $entry.Name
        size = $entry.Length
        sha256 = (Get-FileHash -LiteralPath $entry.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    }
}
$componentIndex = [ordered]@{}
$hasher = [Security.Cryptography.SHA256]::Create()
try {
    foreach ($group in $componentFiles.Keys) {
        $files = $componentFiles[$group]
        if (!$files.Count) { continue }
        $lines = ($files | ForEach-Object { "$($_.sha256) $($_.name)" }) -join "`n"
        $key = ([BitConverter]::ToString($hasher.ComputeHash($utf8.GetBytes($lines)))).Replace('-', '').ToLowerInvariant()
        $componentIndex[$group] = [ordered]@{ key = $key; files = $files }
    }
} finally {
    $hasher.Dispose()
}
[IO.File]::WriteAllText((Join-Path $payloadDir 'runtime.json'), (ConvertTo-Json -InputObject $componentIndex -Depth 6 -Compress), $utf8)
if (Test-Path -LiteralPath $payload) { Remove-Item -LiteralPath $payload -Force }
Compress-Archive -Path (Join-Path $payloadDir '*') -DestinationPath $payload -CompressionLevel Optimal
$payloadLengthFile = Join-Path $temp 'payload-length.txt'
Set-Content -LiteralPath $payloadLengthFile -Value (Get-Item -LiteralPath $payload).Length -Encoding ASCII

$common = @(
    '/nologo', '/noconfig', '/nostdlib+', '/target:winexe', '/platform:x64', '/optimize+', '/utf8output',
    "/r:$ref\mscorlib.dll", "/r:$ref\System.dll", "/r:$ref\System.Core.dll",
    "/r:$ref\System.Drawing.dll", "/r:$ref\System.Windows.Forms.dll",
    "/r:$ref\System.IO.Compression.dll", "/r:$ref\System.IO.Compression.FileSystem.dll"
)

$setupName = "JiuDown-v$Version-windows-x64-Setup.exe"
$portableName = "JiuDown-v$Version-windows-x64-Portable.exe"

Write-Host "编译安装版 $setupName…"
$installer = Join-Path $out $setupName
& $csc @common "/resource:$payload,payload.zip" "/win32icon:$icon" "/out:$installer" (Join-Path $project 'tools\Setup.cs')
if ($LASTEXITCODE -ne 0) { throw "安装版编译失败：$LASTEXITCODE" }

Write-Host "编译便携版 $portableName…"
$portable = Join-Path $out $portableName
& $csc @common "/resource:$payloadLengthFile,payload-length.txt" "/win32icon:$icon" "/out:$portable" (Join-Path $project 'tools\PortableLauncher.cs')
if ($LASTEXITCODE -ne 0) { throw "便携版编译失败：$LASTEXITCODE" }
$source = [IO.File]::OpenRead($payload)
try {
    $output = [IO.File]::Open($portable, [IO.FileMode]::Append, [IO.FileAccess]::Write, [IO.FileShare]::None)
    try { $source.CopyTo($output) } finally { $output.Dispose() }
} finally {
    $source.Dispose()
}

$manifest = @(
    'JiuDown 本地构建',
    '===============',
    '',
    $setupName,
    '  安装到当前用户 LocalAppData\JiuDown，创建桌面与开始菜单快捷方式，附卸载脚本。',
    '',
    $portableName,
    '  直接运行此文件。主程序释放到 data\app，不会在顶层生成额外的 exe。',
    '  便携版的辅助组件在首次用到时从 EXE 解包到 data\runtime。',
    '  如需迁移现有配置和下载记录，请复制整个文件夹。',
    '',
    '两个版本均内置 yt-dlp 与完整 FFmpeg 运行库，首次启动无需联网安装下载核心。',
    '粘贴 BT v1 / v2 磁力链后点“获取”，或直接把 .torrent 拖进输入框，勾选文件后下载。',
    '视频链接点“获取”后，再选择可用清晰度与文件类型。'
    '网页资源抓取和动态网页抓取默认关闭。需要列出页面中的资源时，可在“设置 → 网页抓取”开启资源抓取。'
    '页面依赖脚本加载资源时，可同时启用动态网页抓取，需要本机已安装 Edge 或 Chrome。'
    if ($IncludeScrapling) { '设置中的“优先使用 Scrapling”适用于静态和动态网页抓取，组件按需启动。' }
) -join "`n"
Set-Content -LiteralPath (Join-Path $out 'README.txt') -Value $manifest -Encoding UTF8

$hashes = Get-FileHash -LiteralPath $installer, $portable -Algorithm SHA256 |
    ForEach-Object { '{0}  {1}' -f $_.Hash, (Split-Path -Leaf $_.Path) }
[System.IO.File]::WriteAllLines((Join-Path $out 'SHA256SUMS.txt'), [string[]] $hashes, (New-Object System.Text.UTF8Encoding($false)))

Write-Host "完成：$out"
Get-ChildItem -LiteralPath $out | Select-Object Name, Length | Format-Table -AutoSize
