# JiuDown Skill

## Read a title and preview URL

Run `powershell -NoProfile -File scripts/jiudown.ps1 read "URL" --preview`
or `bash scripts/jiudown.sh read "URL" --preview` from the skill directory.
The wrapper uses Python 3.9+ without third-party packages. It returns
`data.title`, `data.image` (null if unavailable), and the copyright notice.
This static mode does not fetch images. Omit the flag for the resource list.

## Codex and dsh on Windows x64

For Codex, use the repository's plugin installation instructions
or run `powershell -NoProfile -File tools/install-skill-fast.ps1 -Agents codex`
from this directory in a checkout. The installer registers a compact local
marketplace under `$CODEX_HOME/jiudown-marketplace` and installs the plugin
through Codex CLI. It adds a tiny `$jiudown` shortcut in the Codex skills directory
that reads the enabled plugin skill in the current session. Use `-SkillOnly` or `--skill-only` only for standalone use.
For dsh pass `-Agents dsh -DshProfile desktop` or use
`bash tools/install-skill.sh --agents dsh --dsh-profile desktop` on Unix.
The installer links this checkout into the selected profile. Keep it in
place. For a portable package run `npm pack --ignore-scripts` at the repo
root and install the resulting archive with `dsh plugin --profile desktop add PATH`.
Reload the profile to activate the skill. Register only the requested agent.

The launcher uses a shared versioned cache under `%LOCALAPPDATA%\JiuDown\skill`.
The Skill CLI keeps configuration and records outside the versioned cache.
Use `JIUDOWN_CACHE` for another cache or `JIUDOWN_SKILL_ROOT` for another data root.
The main project CLI runs in portable mode with separate settings. Pass
`project help` to list all its commands, including Pixiv discovery and `get`.
For a local custom Skill CLI set `JIUDOWN_SKILL_CLI` explicitly.

## Install once, use offline

With network access, pass `-Full` to the installer or run
`powershell -NoProfile -File scripts/jiudown.ps1 install-runtime --yes`.
To provision a disconnected machine, download every URL in
[scripts/runtime.json](scripts/runtime.json) using its original filename
and point `JIUDOWN_ASSETS` at that directory. The same SHA-256 checks apply.
An interrupted range download resumes on retry. Network content still requires
connectivity. Dynamic rendering additionally needs Edge or Chrome and explicit
permission. Set `JIUDOWN_STATIC=1` for Python 3.9+ static mode without downloads.
On Unix, use `bash scripts/jiudown.sh doctor` with a local CLI or Python.

## Release maintenance

Build the Skill with `cargo build --locked --release` here and the project CLI
with `cargo build --locked --release --bin jiudown-cli` at repository root.
Prepare an input directory with:

- `scrape/` from `tools/build_scrape.ps1 -Python ... -Out ...`.
- `bt/` containing `jiudown-bt.exe` built from `tools/bt-worker`, the upstream
  license and source notices named in [LICENSES.md](LICENSES.md).
- The two pinned upstream media files named in the runtime manifest.

From repository root run `python tools/build_skill_runtime.py TAG OWNER/JiuDown INPUT OUTPUT`.
Use a new immutable tag. Copy the four output archives next to the two upstream
files and run `python tools/test_skill_runtime.py INPUT` on Windows. Commit the
generated manifest and publish the four archives under that tag. Do not upload
the input directory or third-party media packages. The older monolithic bundle
builder is for manually prepared offline installations only.
