param(
    [Parameter(Mandatory = $true)]
    [string] $Baseline,
    [Parameter(Mandatory = $true)]
    [string] $Candidate,
    [ValidateRange(1, 9)]
    [int] $Samples = 3
)
$ErrorActionPreference = 'Stop'
$workspace = (Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
$sandbox = Join-Path $workspace 'TEMP'
New-Item -ItemType Directory -Force -Path $sandbox | Out-Null
$baseline = (Resolve-Path -LiteralPath $Baseline).Path
$candidate = (Resolve-Path -LiteralPath $Candidate).Path
$sandbox = (Resolve-Path -LiteralPath $sandbox).Path
$root = Join-Path $sandbox ('startup-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root | Out-Null

function Measure-Run([string] $Package, [string] $Case, [int] $Index) {
    $folder = Join-Path $root "$Case-$Index"
    New-Item -ItemType Directory -Path $folder | Out-Null
    $launcherPath = Join-Path $folder 'portable-sample.exe'
    $appPath = Join-Path $folder 'data\app\JiuDown.exe'
    $log = Join-Path $folder 'logs\app.log'
    Copy-Item -LiteralPath $Package -Destination $launcherPath

    $watch = [Diagnostics.Stopwatch]::StartNew()
    $launcher = Start-Process -FilePath $launcherPath -WorkingDirectory $folder -WindowStyle Hidden -PassThru
    $app = $null
    try {
        do {
            if ($watch.Elapsed.TotalSeconds -gt 30 -or ($launcher.HasExited -and $launcher.ExitCode -ne 0)) {
                throw 'Portable cold start did not reach the app log'
            }
            Start-Sleep -Milliseconds 40
            $app = Get-Process JiuDown -ErrorAction SilentlyContinue |
                Where-Object { $_.Path -eq $appPath } | Select-Object -First 1
        } until ($app -and (Test-Path -LiteralPath $log))
        $startup = $watch.Elapsed.TotalMilliseconds
        Start-Sleep -Milliseconds 1200
        $app.Refresh()
        $cpuBefore = $app.TotalProcessorTime.TotalMilliseconds
        Start-Sleep -Milliseconds 1600
        $app.Refresh()
        $launcher.Refresh()
        $launcherRss = if ($launcher.HasExited) { 0 } else { $launcher.WorkingSet64 }
        $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($app.Id)" |
            Where-Object { $_.CreationDate -ge $app.StartTime })
        if ($children.Count -ne 0) {
            throw "Idle app started unexpected child components: $($children.Name -join ', ')"
        }
        $runtimeBytes = 0L
        foreach ($relative in @('bin', 'data\runtime')) {
            $runtime = Join-Path $folder $relative
            if (Test-Path -LiteralPath $runtime) {
                $runtimeBytes += (Get-ChildItem -LiteralPath $runtime -File -Recurse |
                    Measure-Object -Property Length -Sum).Sum
            }
        }
        [pscustomobject]@{
            variant = $Case
            cold_to_log_ms = [math]::Round($startup, 1)
            idle_app_rss_mib = [math]::Round($app.WorkingSet64 / 1MB, 2)
            idle_launcher_rss_mib = [math]::Round($launcherRss / 1MB, 2)
            app_cpu_ms_in_1600_ms = [math]::Round($app.TotalProcessorTime.TotalMilliseconds - $cpuBefore, 1)
            extracted_runtime_bytes = $runtimeBytes
        }
    } finally {
        if ($app -and -not $app.HasExited -and $app.Path -eq $appPath) {
            if (-not $app.CloseMainWindow() -or -not $app.WaitForExit(2500)) {
                $app.Kill()
                $null = $app.WaitForExit(2500)
            }
        }
        if (-not $launcher.HasExited -and $launcher.Path -eq $launcherPath) {
            if (-not $launcher.WaitForExit(2000)) {
                $launcher.Kill()
                $null = $launcher.WaitForExit(2500)
            }
        }
    }
}

try {
    $results = @(for ($i = 0; $i -lt $Samples; $i++) {
        Measure-Run $baseline 'baseline' $i
        Measure-Run $candidate 'candidate' $i
    })
    $results | ConvertTo-Json
} finally {
    $resolved = (Resolve-Path -LiteralPath $root).Path
    $prefix = $sandbox.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -or
        (Get-Item -LiteralPath $resolved).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw "Refusing to clean outside the startup test directory: $resolved"
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
