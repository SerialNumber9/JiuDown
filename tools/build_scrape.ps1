param(
    [string] $Project = (Split-Path -Parent $PSScriptRoot),
    [string] $Out = '',
    [string] $Python = ''
)
$ErrorActionPreference = 'Stop'
$project = (Resolve-Path -LiteralPath $Project).Path
if (-not $Out) { $Out = Join-Path $project 'bin' }
if (-not $Python) { $Python = Join-Path $project 'TEMP\scrapling-venv\Scripts\python.exe' }
if (-not (Test-Path -LiteralPath $Python)) {
    throw 'Create TEMP\scrapling-venv with Python 3.12 and install tools\scrape-worker\requirements.txt, or supply -Python.'
}
$work = Join-Path $project 'TEMP\scrape-build'
New-Item -ItemType Directory -Force -Path $Out, $work | Out-Null
& $Python -m PyInstaller --noconfirm --clean --onefile --console --name jiudown-scrape `
    --distpath $Out --workpath $work --specpath $work `
    --collect-all scrapling --collect-all curl_cffi --collect-all patchright `
    --exclude-module playwright --collect-all browserforge --collect-all apify_fingerprint_datapoints `
    --copy-metadata scrapling (Join-Path $project 'tools\scrape-worker\main.py')
if ($LASTEXITCODE -ne 0) { throw "Scrapling worker build failed: $LASTEXITCODE" }
$site = (& $Python -c 'import site; print(site.getsitepackages()[-1])').Trim()
$license = Join-Path $site 'scrapling-0.5.1.dist-info\licenses\LICENSE'
Copy-Item -LiteralPath $license -Destination (Join-Path $Out 'Scrapling-LICENSE.txt')
$notices = Join-Path $Out 'Scrapling-DEPENDENCIES.txt'
& $Python -c @'
import importlib.metadata as m
from pathlib import Path
import sys
parts = ['Scrapling 0.5.1 - https://github.com/D4Vinci/Scrapling\nBSD-3-Clause\n\nBundled dependency notices\n']
for dist in sorted(m.distributions(), key=lambda d: d.metadata.get('Name', '')):
    name = dist.metadata.get('Name', '')
    if name.lower() in {'pip', 'setuptools', 'wheel', 'pyinstaller', 'pyinstaller-hooks-contrib', 'altgraph', 'pefile', 'pywin32-ctypes', 'packaging'}:
        continue
    parts.append(f'\n=== {name} {dist.version} ===\n')
    for item in dist.files or []:
        if ('dist-info' in str(item) and any(word in item.name.lower() for word in ('license', 'copying', 'notice'))):
            path = Path(dist.locate_file(item))
            if path.is_file():
                parts.append(path.read_text(encoding='utf-8', errors='replace') + '\n')
Path(sys.argv[1]).write_text(''.join(parts), encoding='utf-8')
'@ $notices
if ($LASTEXITCODE -ne 0) { throw 'Dependency notice generation failed' }
