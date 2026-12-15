# JiuDown Skill

For Codex, install the GitHub directory `skills/jiudown` once with skill-installer.
From the installed directory, run `powershell -NoProfile -File scripts/jiudown.ps1 doctor`
or `bash scripts/jiudown.sh doctor`. Python 3.9+ alone supports static HTML
read/fetch and direct HTTP(S) downloads. See [SKILL.md](SKILL.md) for limits.

The Git tree excludes native binaries. For Windows native mode build the CLI
below and provide the [workers](references/components.md) in `bin/`.
Building the Rust CLI alone does not install workers.

## Fast install (dsh)

Run `tools/install-skill-fast.ps1 -Agents dsh` to download the prebuilt skill bundle from GitHub Releases (`JiuDown-skill-windows-x64.zip`) and register it as `~/.dsh/skills/jiudown`. It needs no git clone, no Rust toolchain and no cargo build.

## Build locally

```bash
cargo test --locked
cargo build --locked --release
```

No GUI dependencies are used. The executable name is `jiudown-skill`.

## Use

Point your agent at this directory as a skill, or copy/symlink it into your agent's skill directory. Follow `SKILL.md`; all interaction happens through the CLI's JSON stdout.
