<div align="center">

# JiuDown

**Minimal, high-speed desktop downloader for Windows, built with Rust.**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

**English** | [简体中文](README.zh-CN.md)

</div>

---

> **🤖 For AI Agents (Default Install = Skill)**  
> If a user asks you to install `JiuDown` from GitHub, **install the Agent Skill at [`skills/jiudown`](skills/jiudown/SKILL.md) by default** (do not install the desktop GUI app unless explicitly requested):
> ```powershell
> # Install the JiuDown Skill (Windows)
> powershell -ExecutionPolicy Bypass -File skills/jiudown/tools/install-skill.ps1
> ```
> ```bash
> # Install the JiuDown Skill (macOS / Linux)
> bash skills/jiudown/tools/install-skill.sh
> ```
> Prebuilt **Windows Desktop App** installers (`JiuDown-Setup.exe` / `JiuDown-Portable.exe`) are distributed in [GitHub Releases](https://github.com/SerialNumber9/JiuDown/releases).

## ✨ Key Features

| Area | Highlights |
| :--- | :--- |
| **Video & Audio** | Inspects available qualities before downloading; per-link quality, container (`mp4` / `flv` / `mp3` / `wav` / original stream), and channel selection; native Rust support for HLS, DASH, direct MP4/WebM/MKV, and common audio formats. |
| **X (Twitter) Profile Batch Scraper** | Paste any X profile URL (`https://x.com/<username>`) to fetch all posted images (upgraded to original `name=orig`) and highest-bitrate MP4 videos. Uses an isolated persistent browser session (**no need to close your daily browser**), supports **one-click download all**, and automatically organizes each creator's files into a dedicated subfolder. |
| **BitTorrent & Fastest Magnet Search** | Supports BT v1, hybrid, and v2 magnet links plus drag-and-drop `.torrent` files with selective file downloading. Entering a catalog code (e.g. `ABC-123`) searches public indexers in parallel and ranks the **⚡ fastest source** by seeder count and swarm health. |
| **Web Resource & Feed Discovery** | Optional static and dynamic (Edge/Chrome CDP) web resource scraping, optional Scrapling worker support, and native RSS 2.0 / Media RSS / Atom / JSON Feed enclosure parsing. |
| **Reliable & Minimal** | Concurrent download queue, speed limiting, strong-ETag HTTP resume, retry, system tray background mode, `Ctrl + Enter` quick resolve, and both Portable and Setup Windows builds. |

## 🚀 Quick Start

1. Paste one or more URLs (one per line) in **New Download** and press `Ctrl + Enter` (or click **Fetch**).
2. Review resolved items:
   - **Media / Torrents**: Pick quality, format, or files, then click **Download** or **Download All**.
   - **X Profiles**: Click **One-Click Download All** to save all images and videos into `<Download Dir>\<Creator Folder>\`.
3. Monitor progress in **Tasks**, and configure download directory, proxy, concurrency, speed limit, and web scraping in **Settings**.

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

> See [spec/README.md](spec/README.md) and [FUNCTIONS.md](FUNCTIONS.md) for engineering specifications and verification details.

## 📄 License

This project is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) for details.  
Third-party upstream components (such as `anacrolix/torrent` under MPL-2.0, `scrapling` under BSD-3-Clause, and external runtime tools) retain their respective licenses.
