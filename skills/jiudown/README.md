# JiuDown Skill

Agent-agnostic, no-window downloader skill.

`SKILL.md` is the entry point for any agent that can read files and run shell commands. The bundled CLI is Windows x64; runtime binaries are in `bin/` and tracked with Git LFS.

## Layout

- `SKILL.md`: portable Agent Skills entry point.
- `src/`: headless Rust CLI and download core.
- `bin/`: bundled runtime components and license notices.
- `tools/`: optional worker sources for rebuilding/auditing.
- `references/`: detailed command and component documentation.
- `scripts/`: shell wrappers for locating the CLI.

## Build locally

```bash
cargo test --locked
cargo build --locked --release
```

No GUI dependencies are used. The executable name is `jiudown-skill`.

## Use

Point your agent at this directory as a skill, or copy/symlink it into your agent's skill directory. Follow `SKILL.md`; all interaction happens through the CLI's JSON stdout.
