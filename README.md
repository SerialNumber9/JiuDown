<div align="center">

<img src="resources/app.png" alt="JiuDown" width="128" height="128" />

# JiuDown

**For structured media extraction, AI agents can call the JiuDown CLI directly instead of writing a new script for each task.**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

**English** | [简体中文](README.zh-CN.md)

</div>

---

> Try asking “List the video resolutions and subtitles on this page. Wait for me to choose before downloading.”

JiuDown provides native plugins for **Codex, Claude Code and DeepSeek Harness (dsh)**. Antigravity loads the same [Skill](skills/jiudown/SKILL.md) through its Skills & Rules list. You can also use the Rust CLI or the [Windows and Linux desktop app](https://github.com/SerialNumber9/JiuDown/releases) independently.

![100 short web summaries: 93.03% fewer input tokens and 85.96% fewer total tokens](resources/token-usage.svg)

**Across 100 short web summaries, JiuDown reduced model input tokens by 93.03% and total input and output tokens by 85.96%** compared with the same model using Codex’s default page reader. These figures cover summary calls only, excluding agent orchestration and skill loading.

Use `read URL --article` for a bounded excerpt. Add `--query "topic"` to prioritize relevant paragraphs or `--more` for more context.

## Install for your agent

Send the following request to the agent you want to use.

> Install https://github.com/SerialNumber9/JiuDown for this agent only. Follow [SKILL.md](SKILL.md) at the repository root and verify that JiuDown is available.

For manual installation, choose one section below. Each plugin includes the Skill.

### Codex native plugin

Use `$jiudown` in a new session after installing with the repository scripts. For example, `$jiudown list the videos on this page`. The shortcut asks Codex to read the enabled plugin’s instructions.

The CLI commands below install the plugin alone (`$jiudown:jiudown`). To add the shortcut, copy [codex-shortcut.md](skills/jiudown/tools/codex-shortcut.md) to `$CODEX_HOME/skills/jiudown/SKILL.md` (default `~/.codex/skills/jiudown/SKILL.md`) if the directory is absent. After uninstalling the plugin, remove only that shortcut file.

```sh
codex plugin marketplace add https://github.com/SerialNumber9/JiuDown.git
codex plugin add jiudown@jiudown-tools
codex plugin list -m jiudown-tools --json
```

### Claude Code plugin

From a checkout, replace the first command with `claude plugin marketplace add .`. Run `/reload-plugins` in Claude Code to use `/jiudown:jiudown`.

```sh
claude plugin marketplace add https://github.com/SerialNumber9/JiuDown.git --sparse .claude-plugin skills
claude plugin install jiudown@jiudown-tools --scope user
claude plugin details jiudown
```

### DeepSeek Harness plugin

Install in the target profile. Replace `desktop` for another profile. Reload the profile to use `jiudown`. Skip standalone skill registration.

```sh
dsh plugin --profile desktop add https://codeload.github.com/SerialNumber9/JiuDown/tar.gz/refs/heads/main
```

### Antigravity native registration

Run the appropriate command below from the repository root. Registration copies real files to [Antigravity's global skill directory](https://antigravity.google/docs/skills/) at `~/.gemini/config/skills/jiudown/` for the App and CLI. Registration works offline. Check **Plugins → Installed → Skills & Rules** for `/jiudown`. If the list was already open, reload the window (Ctrl+R on Windows) and expand the list again.

- Windows `powershell -NoProfile -File skills/jiudown/tools/install-skill.ps1 -Agents antigravity`
- Linux / macOS `bash skills/jiudown/tools/install-skill.sh --agents antigravity`

### Windows x64 local install

From a checkout, register the local plugin with the command below. Replace `codex` with `claude` or `dsh` as needed. For dsh, use `-DshProfile NAME` to select a profile. Keep the checkout for linked installs. Use `-SkillOnly` only for a standalone installation.

```powershell
powershell -NoProfile -File skills/jiudown/tools/install-skill-fast.ps1 -Agents codex
```

Without a target, the script requires one unambiguous session marker. Use `-Agents codex,dsh` only on explicit request. Both share a ~2.5 MB core. Scraping, BT, media tools and the project CLI download on demand with pinned SHA-256 checks. Use `-Full` to prefetch all components (~270 MB total).

`doctor` reports `native-lazy` when the core is ready and `fully_installed` when all components are present. Linux and macOS use an existing local CLI or Python 3.9+ static mode. [Installation and offline use](skills/jiudown/README.md)

### Standalone Skill

For other compatible agents, install only [skills/jiudown](skills/jiudown) in the requesting agent’s private skills directory. The root `SKILL.md` is the installation guide. For Codex, Claude Code or dsh, use `-SkillOnly` (PowerShell) or `--skill-only` (Bash) to skip plugin registration.

## ✨ Key Features

| Area | Highlights |
| :--- | :--- |
| **Video & Audio** | Inspects available qualities before downloading; per-link quality, container (`mp4` / `flv` / `mp3` / `wav` / original stream), and channel selection; native Rust support for HLS, DASH, direct MP4/WebM/MKV, and common audio formats. |
| **X & Pixiv Batch Scrapers** | Paste any X profile (`https://x.com/<username>`) or Pixiv artwork/artist (`https://www.pixiv.net/artworks/<pid>`, `pid:<id>`, `https://www.pixiv.net/users/<uid>`) to fetch original images & highest-bitrate MP4 videos, with **one-click download all** and per-creator folders. Public X content works without login popups; authorized full/restricted scraping is supported via the bundled MV3 extension (`extensions/jiudown-cookie-bridge`) + `jiudown-cli x-auth --listen` (mandatory one-time token, extension-only CORS, Windows DPAPI / Unix `0600` storage). |
| **BitTorrent & Fastest Magnet Search** | Supports BT v1, hybrid, and v2 magnet links plus drag-and-drop `.torrent` files with selective file downloading. Entering a catalog code (e.g. `ABC-123`) searches public indexers in parallel and ranks the **⚡ fastest source** by seeder count and swarm health. |
| **Web Resource & Feed Discovery** | Optional static and dynamic (Edge/Chrome CDP) web resource scraping, optional Scrapling worker support, and native RSS 2.0 / Media RSS / Atom / JSON Feed enclosure parsing. |
| **Fast, Reliable & Low-Memory** | Work-stealing range downloads with strict `Content-Range` + strong `ETag` validation and fixed-buffer positional `seek_write`/`write_at`; shared HTTP/2 adaptive pool + AIMD batch concurrency; HLS/DASH streaming segment pipeline with `-c copy` remux; GUI list pagination & Windows tray working-set trim; Portable and Setup builds. |

## 🚀 GUI Usage

1. **Launch**: Download `JiuDown-*-Setup.exe` (installer) or `JiuDown-*-Portable.exe` (portable) from [GitHub Releases](https://github.com/SerialNumber9/JiuDown/releases) and open it.
2. **Add links** in **New Download**:
   - Paste one or more URLs (one per line) — supports video/audio sites, direct links, `magnet:?`, `thunder://`, `ipfs://`, X profile URLs (`https://x.com/<username>`), or catalog codes (`ABC-123`).
   - You can also drag and drop local `.torrent` files directly into the input box.
   - Press `Ctrl + Enter` (or click **Fetch**) to inspect available options.
3. **Start downloading**:
   - **Videos / Audio / Torrents**: Pick your preferred quality, format (`mp4`/`flv`/`mp3`/`wav`/original), or files, then click **Download** or **Download All**.
   - **X Profiles**: Click **One-Click Download All** to save all images and MP4 videos into `<Download Dir>\<Creator Folder>\`.
4. **Manage tasks & settings**:
   - Switch to **Tasks** to view progress, speed, **Pause / Resume**, retry failed items, or open the output folder.
   - Switch to **Settings** to change **Language (English / 简体中文)**, download folder, concurrency (up to 16), speed limit, proxy, subtitles/thumbnail embedding, and auto-open folder.

## 🖥️ Platform Support

| Platform | GUI (`jiudown`) | Native CLI (`jiudown-cli`) | Release Package |
| :--- | :--- | :--- | :--- |
| **Windows x64** | ✅ Verified | ✅ Verified | `Setup.exe` / `Portable.exe` |
| **Linux x86_64** | ✅ Verified (Ubuntu X11/Wayland + D-Bus tray) | ✅ Verified | `linux-x86_64.tar.gz` |
| **macOS x86_64** | ⚠️ CI-built (GUI manual test pending) | ✅ CI-verified (`macos-15-intel`) | `macos-x86_64.tar.gz` |

## ⌨️ Native CLI (`jiudown-cli`)

`jiudown-cli` is a standalone, zero-GUI console binary sharing the exact same Rust core as the desktop app (no OpenGL/window overhead, JSON output, ideal for scripts and AI Agents):

```bash
# Build standalone CLI
cargo build --release --bin jiudown-cli

# Show commands & flags
jiudown-cli help

# Check runtime components
jiudown-cli doctor

# Probe any URL, catalog code, thunder/qqdl/flashget/IPFS, or torrent
jiudown-cli probe "https://example.com/video.mp4"

# Extract all original images & highest-bitrate MP4s from an X profile
jiudown-cli x-profile "https://x.com/<username>"

# Extract Pixiv artwork (by URL or pid:<id>) or artist profile
jiudown-cli pixiv "pid:12345678"
jiudown-cli pixiv "https://www.pixiv.net/users/<uid>"

# Parallel fastest magnet search by catalog code
jiudown-cli magnet-search "ABC-123"

# Resolve and download directly to a folder (optional --proxy)
jiudown-cli get "https://example.com/file.zip" --out "./downloads"
```

## 🛠️ Build & Package

### Prerequisites
- **Run from source**: Windows x64 + Rust toolchain (2024 Edition)
- **Build release packages**: Go 1.26+ (for the BT helper). Python 3.12 + PyInstaller is only required if bundling the optional Scrapling worker.

### Run
```powershell
cargo run --release
```

### Build Release (`dist`)
```powershell
# Standard release (outputs JiuDown-安装版.exe & JiuDown-便携版.exe in dist/)
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1

# Optional: bundle Scrapling compatibility worker
uv venv --python 3.12 TEMP/scrapling-venv
uv pip install --python TEMP/scrapling-venv/Scripts/python.exe -r tools/scrape-worker/requirements-lock.txt
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1 -IncludeScrapling
```

> See [FUNCTIONS.md](FUNCTIONS.md) for the full feature list.

## 📄 License

This project is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) for details.  
Third-party upstream components (such as `anacrolix/torrent` under MPL-2.0, `scrapling` under BSD-3-Clause, and external runtime tools) retain their respective licenses.
