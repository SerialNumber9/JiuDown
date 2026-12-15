<div align="center">

# JiuDown

**Agent-native CLI downloader & Skill (with optional Windows/Linux desktop GUI), built in Rust.**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

**English** | [简体中文](README.zh-CN.md)

</div>

---

For agents installing JiuDown from GitHub, default to the [skill](skills/jiudown/SKILL.md) unless the user requests the desktop app.

### Quick install for Codex

Send this request to Codex. Only the Python 3.9+ standard library is required.

> Use skill-installer to install https://github.com/SerialNumber9/JiuDown/tree/main/skills/jiudown and run the doctor command in SKILL.md in the installed directory. Skip builds and additional downloads.

- Windows `powershell -NoProfile -File scripts/jiudown.ps1 doctor`
- Linux / macOS `bash scripts/jiudown.sh doctor`

Static mode reads pages, saves HTML and downloads direct links. Dynamic rendering, media processing and BT require native components. Skip the link scripts if already installed through Codex.

### Quick install for dsh (prebuilt skill bundle)

Download the prebuilt skill bundle from the latest GitHub Release and register it for dsh: one download and one extract, no Rust toolchain and no cargo build.

```powershell
powershell -ExecutionPolicy Bypass -File skills/jiudown/tools/install-skill-fast.ps1 -Agents dsh
```

Add `-Lite` for the half-size read-only bundle (`JiuDown-skill-windows-x64-lite.zip`, static `read`/`fetch` only).

### Other agents or local development

> ```powershell
> # Windows (install for all supported agents, or specify -Agents antigravity,claude,codex,dsh)
> powershell -ExecutionPolicy Bypass -File skills/jiudown/tools/install-skill.ps1
> ```
> ```bash
> # Linux / macOS (install for all supported agents, or specify --agents antigravity,claude,codex,dsh)
> bash skills/jiudown/tools/install-skill.sh
> ```
> Prebuilt **Windows & Linux** binaries are distributed in [GitHub Releases](https://github.com/SerialNumber9/JiuDown/releases).

## ✨ Key Features

| Area | Highlights |
| :--- | :--- |
| **Video & Audio** | Inspects available qualities before downloading; per-link quality, container (`mp4` / `flv` / `mp3` / `wav` / original stream), and channel selection; native Rust support for HLS, DASH, direct MP4/WebM/MKV, and common audio formats. |
| **X & Pixiv Batch Scrapers** | Paste any X profile (`https://x.com/<username>`) or Pixiv artwork/artist (`https://www.pixiv.net/artworks/<pid>`, `pid:<id>`, `https://www.pixiv.net/users/<uid>`) to fetch all original images & highest-bitrate MP4 videos, with **one-click download all** and per-creator folder organization. |
| **BitTorrent & Fastest Magnet Search** | Supports BT v1, hybrid, and v2 magnet links plus drag-and-drop `.torrent` files with selective file downloading. Entering a catalog code (e.g. `ABC-123`) searches public indexers in parallel and ranks the **⚡ fastest source** by seeder count and swarm health. |
| **Web Resource & Feed Discovery** | Optional static and dynamic (Edge/Chrome CDP) web resource scraping, optional Scrapling worker support, and native RSS 2.0 / Media RSS / Atom / JSON Feed enclosure parsing. |
| **Reliable & Minimal** | Concurrent download queue, speed limiting, strong-ETag HTTP resume, retry, system tray background mode, `Ctrl + Enter` quick resolve, and both Portable and Setup Windows builds. |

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
| **macOS** | ⚠️ Source-compatible (untested) | ⚠️ Source-compatible (untested) | Build from source |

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
