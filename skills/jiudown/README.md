# JiuDown Skill

## Codex and dsh on Windows x64

Install this directory with your agent's skill installer and run
`powershell -NoProfile -File scripts/jiudown.ps1 doctor` from it.
Alternatively run `powershell -NoProfile -File tools/install-skill-fast.ps1`
from this source directory. Pass only the caller's name with `-Agents codex`
or `-Agents dsh`. With no target, installation stops unless one active agent
can be identified. Existing agent directories are never used for detection.
Use a multi-agent list only if explicitly requested. Existing installations
with a different manifest are left intact. Move them aside before upgrading.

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
