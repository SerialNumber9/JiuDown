#requires -Version 5.1
# Install the same small, self-contained skill directory for the caller unless explicit targets are supplied.
param(
    [string[]] $Agents = @('auto'),
    [ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$')]
    [string] $DshProfile = 'desktop',
    [switch] $SkillOnly,
    [switch] $Full
)
$ErrorActionPreference = 'Stop'
$source = Split-Path -Parent $PSScriptRoot
if ($Agents.Count -eq 1 -and $Agents[0] -eq 'auto') {
    . (Join-Path $PSScriptRoot 'resolve-agent.ps1')
    $Agents = @(Get-JiuDownCaller)
}
if (!$Agents.Count) { throw 'Missing agent target' }
$codex = if ($env:CODEX_HOME) { $env:CODEX_HOME } else { Join-Path $env:USERPROFILE '.codex' }
$homes = @{
    claude = if ($env:CLAUDE_CONFIG_DIR) { $env:CLAUDE_CONFIG_DIR } else { Join-Path $env:USERPROFILE '.claude' }
    codex = $codex
    dsh = Join-Path $env:USERPROFILE '.dsh'
    antigravity = Join-Path $env:USERPROFILE '.gemini/config'
}
$targets = @()
$plugin = $false
$claudePlugin = $false
$dshPlugin = $false
$repo = Split-Path -Parent (Split-Path -Parent $source)
$market = Join-Path $codex 'jiudown-marketplace'
$manifest = Join-Path $repo '.agents/plugins/marketplace.json'
$descriptor = Join-Path $repo 'skills/.codex-plugin/plugin.json'
foreach ($agent in (($Agents -join ',') -split ',' | Select-Object -Unique)) {
    if (!$homes.ContainsKey($agent)) { throw "Expected antigravity, claude, codex or dsh, got $agent" }
    $dest = Join-Path $homes[$agent] 'skills\jiudown'
    if ($agent -eq 'claude' -and !$SkillOnly) {
        if (!(Test-Path -LiteralPath "$repo/.claude-plugin/marketplace.json") -or
            !(Test-Path -LiteralPath "$repo/skills/.claude-plugin/plugin.json") -or
            !(Get-Command claude -ErrorAction SilentlyContinue)) {
            throw 'Native Claude installation requires a checkout and Claude Code CLI. Use -SkillOnly for standalone mode.'
        }
        $claudePlugin = $true
        continue
    }
    if ($agent -eq 'dsh' -and !$SkillOnly) {
        if (!(Test-Path -LiteralPath "$repo/dsh/index.mjs") -or !(Get-Command dsh -ErrorAction SilentlyContinue)) {
            throw 'Native dsh installation requires a checkout and the dsh CLI. Use -SkillOnly for standalone mode.'
        }
        $dshPlugin = $true
        continue
    }
    if ($agent -eq 'codex' -and !$SkillOnly) {
        $client = $env:CODEX_APP_RUNTIME_CLI_PATH
        if (!$client -or ![IO.File]::Exists($client)) {
            $client = (Get-Command codex -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
        }
        if (!$client -or !(Test-Path -LiteralPath $manifest) -or !(Test-Path -LiteralPath $descriptor)) {
            throw 'Codex plugin installation requires the repository checkout and Codex CLI. For a standalone skill use -SkillOnly.'
        }
        $plugin = $true
        $dest = Join-Path $market 'skills/jiudown'
    }
    if ($agent -eq 'codex' -and $plugin -and (Test-Path -LiteralPath $dest)) {
        if ((Get-Item -LiteralPath $dest -Force).LinkType -or
            !(Test-Path -LiteralPath "$market/skills/.codex-plugin/plugin.json")) {
            throw "Unrecognized marketplace directory left intact: $dest"
        }
        $targets += $dest
        continue
    }
    if (Get-Item -LiteralPath $dest -Force -ErrorAction SilentlyContinue) {
        $current = Join-Path $dest 'scripts\runtime.json'
        if ((Get-Item -LiteralPath $dest -Force).LinkType -or
            !(Test-Path -LiteralPath (Join-Path $dest 'SKILL.md') -PathType Leaf) -or
            !(Test-Path -LiteralPath $current) -or
            [IO.File]::ReadAllText($current) -ne [IO.File]::ReadAllText("$source\scripts\runtime.json")) {
            throw "Existing skill left intact. Move it aside before upgrading: $dest"
        }
        Write-Host "Already installed: $dest"
    } else { $targets += $dest }
}
$manager = Join-Path $source 'scripts\runtime.ps1'
# Register Antigravity even offline. Its wrapper fetches the core on first use.
$cli = $null
if ($Full -or ($SkillOnly -and ($Agents -join ',') -match 'codex|dsh')) { $cli = & $manager core }
if ($Full) {
    foreach ($group in 'scrape','bt','media','project') { & $manager $group }
}
foreach ($dest in $targets) {
    $parent = Split-Path -Parent $dest
    $stage = Join-Path $parent ('.jiudown-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($stage) | Out-Null
    try {
        foreach ($name in 'SKILL.md','LICENSES.md','README.md','references','scripts') {
            Copy-Item -LiteralPath (Join-Path $source $name) -Destination $stage -Recurse
        }
        $worker = Join-Path $stage 'tools\scrape-worker'
        [IO.Directory]::CreateDirectory($worker) | Out-Null
        foreach ($name in 'static_cli.py','resource_types.py','preview.py','article.py') {
            Copy-Item -LiteralPath (Join-Path $source "tools\scrape-worker\$name") -Destination $worker
        }
        if ($plugin -and $dest -eq (Join-Path $market 'skills/jiudown') -and [IO.Directory]::Exists($dest)) {
            Copy-Item -Path "$stage/*" -Destination $dest -Recurse -Force
        } else {
            [IO.Directory]::Move($stage, $dest)
        }
        Write-Host "Installed: $dest"
    } finally {
        if ([IO.Directory]::Exists($stage)) { [IO.Directory]::Delete($stage, $true) }
    }
}
if ($claudePlugin) {
    & claude plugin marketplace add $repo
    if ($LASTEXITCODE) { throw 'Claude marketplace registration failed' }
    & claude plugin install jiudown@jiudown-tools --scope user
    if ($LASTEXITCODE) { throw 'Claude plugin installation failed' }
}
if ($dshPlugin) {
    & dsh plugin --profile $DshProfile add "link:$repo"
    if ($LASTEXITCODE) { throw 'dsh plugin installation failed' }
}
if ($plugin) {
    # Keep the marketplace outside the checkout. Codex copies the whole plugin
    # source, including any ignored Rust target/ or build data in a developer tree.
    foreach ($item in @('.agents/plugins/marketplace.json','skills/.codex-plugin/plugin.json')) {
        $path = Join-Path $market $item
        [IO.Directory]::CreateDirectory((Split-Path -Parent $path)) | Out-Null
        Copy-Item -LiteralPath (Join-Path $repo $item) -Destination $path -Force
    }
    & $client plugin marketplace add $market
    if ($LASTEXITCODE) { throw 'Codex marketplace registration failed' }
    & $client plugin add jiudown@jiudown-tools
    if ($LASTEXITCODE) { throw 'Codex plugin installation failed' }
    # The shortcut delegates to the active plugin without pinning a cache version.
    $shortcut = Join-Path $codex 'skills/jiudown'
    $template = Join-Path $PSScriptRoot 'codex-shortcut.md'
    if (Get-Item -LiteralPath $shortcut -Force -ErrorAction SilentlyContinue) {
        $file = Join-Path $shortcut 'SKILL.md'
        if (!(Test-Path -LiteralPath $file -PathType Leaf) -or
            [IO.File]::ReadAllText($file) -ne [IO.File]::ReadAllText($template)) {
            Write-Warning "Existing skill left intact. Shortcut skipped: $shortcut"
        }
    } else {
        New-Item -ItemType Directory -Path $shortcut -ErrorAction Stop | Out-Null
        [IO.File]::Copy($template, (Join-Path $shortcut 'SKILL.md'), $false)
    }
}
if ($cli) { Write-Host "Shared native core: $cli" }
