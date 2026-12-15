# JiuDown Skill

For Codex, install the GitHub directory `skills/jiudown` once with skill-installer.
From the installed directory, run `powershell -NoProfile -File scripts/jiudown.ps1 doctor`
or `bash scripts/jiudown.sh doctor`. Python 3.9+ alone supports static HTML
read/fetch and direct HTTP(S) downloads. See [SKILL.md](SKILL.md) for limits.

The Git tree excludes native binaries. For Windows native mode build the CLI
below and provide the [workers](references/components.md) in `bin/`.
Building the Rust CLI alone does not install workers.

## Native dsh bundles (Windows x64)

From the repository root run `tools/build_skill_bundle.ps1 -BinDir PATH`
with a prepared runtime directory. Repeat with `-Lite` for the scraper-only
variant. Publish each ZIP and its .sha256 sidecar together under the same tag.
The default build refreshes the Rust CLI. Use `-SkipBuild` to reuse a build.

Run `tools/install-skill-fast.ps1 -Version TAG` from this skill directory
or pass `-BundlePath PATH` for offline installation. Add `-Lite` for the
scraper variant. Supply `-Sha256 HASH` to pin a trusted digest instead of
reading the sidecar. Only `~/.dsh/skills/jiudown` is installed. Existing
directories and links are left intact.

## Build locally

```bash
cargo test --locked
cargo build --locked --release
```

No GUI dependencies are used. The executable name is `jiudown-skill`.

## Use

Point your agent at this directory as a skill, or copy/symlink it into your agent's skill directory. Follow `SKILL.md`; all interaction happens through the CLI's JSON stdout.
