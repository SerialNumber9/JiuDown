<div align="center">

# JiuDown

**极简、高速的 Windows 桌面下载器（Rust）**  
**Minimal, high-speed desktop downloader for Windows, built with Rust.**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20x64-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

[简体中文](#-简体中文) · [English](#-english)

</div>

---

## 🇨🇳 简体中文

### ✨ 核心特性

| 模块 | 能力说明 |
| :--- | :--- |
| **视频与音频** | 先解析可用清晰度，再逐条选择画质、封装格式（`mp4` / `flv` / `mp3` / `wav` / 原始音视频）与声道；支持原生 HLS、DASH、MP4/WebM/MKV 直链与常见音频直链。 |
| **X（Twitter）博主主页批量抓取** | 直接粘贴博主主页链接（如 `https://x.com/<username>`），自动抓取该博主发布的全部图片（原图 `name=orig`）与最高码率 MP4 视频；独立持久化登录会话，**无需关闭日常浏览器**；支持**一键全部下载**并自动按博主归类到独立子文件夹。 |
| **BitTorrent 与番号磁力检索** | 支持 BT v1 / 混合 / 纯 v2 磁力链与本地 `.torrent` 拖入，可勾选单文件下载；输入编号（如 `ABC-123`）自动多源并行检索磁力链，按做种/下载健康度智能推荐 **⚡ 最速下载源**。 |
| **网页资源与订阅抓取** | 支持静态网页资源发现、Edge/Chrome 动态渲染抓取、可选 Scrapling 兼容组件，以及 RSS 2.0 / Media RSS / Atom / JSON Feed 附件解析。 |
| **可靠传输与极简体验** | 支持队列并发、限速、断点续传（强 ETag 校验）、失败重试、系统托盘后台下载、`Ctrl + Enter` 快捷解析与便携/安装双版本分发。 |

### 🚀 快速上手

1. 在左侧 **「新建下载」** 粘贴链接（支持每行一条批量粘贴，也支持直接输入 `BV` / `av` 号或番号），按 `Ctrl + Enter` 或点击 **「获取」**。
2. 解析完成后，按需选择清晰度、格式或勾选资源：
   - **普通媒体 / 种子**：确认参数后点击 **「下载」** 或 **「全部下载」**。
   - **X 博主主页**：点击 **「一键全部下载」**，所有图片和视频将自动保存至 `<下载目录>\<博主文件夹>\`。
3. 在 **「下载任务」** 中查看实时进度、速度与输出目录；在 **「设置」** 中配置保存目录、代理、并发数、限速与网页抓取选项。

### 🛠️ 从源码运行与打包

#### 环境要求
- **运行**：Windows x64 + Rust 工具链（2024 Edition）
- **打包发布包**：额外需要 Go 1.26+（用于构建 BT 辅助组件）；如需内置 Scrapling 兼容组件，还需 Python 3.12 + PyInstaller。

#### 本地运行
```powershell
cargo run --release
```

#### 构建发布包（`dist`）
```powershell
# 标准发布包（生成 JiuDown-安装版.exe 与 JiuDown-便携版.exe）
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1

# 可选：包含 Scrapling 兼容组件
uv venv --python 3.12 TEMP/scrapling-venv
uv pip install --python TEMP/scrapling-venv/Scripts/python.exe -r tools/scrape-worker/requirements-lock.txt
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1 -IncludeScrapling
```

> 更多工程规格与验收说明见 [spec/README.md](spec/README.md) 与 [FUNCTIONS.md](FUNCTIONS.md)。

---

## 🇺🇸 English

### ✨ Key Features

| Area | Highlights |
| :--- | :--- |
| **Video & Audio** | Inspects available qualities before downloading; per-link quality, container (`mp4` / `flv` / `mp3` / `wav` / original stream), and channel selection; native Rust support for HLS, DASH, direct MP4/WebM/MKV, and common audio formats. |
| **X (Twitter) Profile Batch Scraper** | Paste any X profile URL (`https://x.com/<username>`) to fetch all posted images (upgraded to original `name=orig`) and highest-bitrate MP4 videos. Uses an isolated persistent browser session (**no need to close your daily browser**), supports **one-click download all**, and automatically organizes each creator's files into a dedicated subfolder. |
| **BitTorrent & Fastest Magnet Search** | Supports BT v1, hybrid, and v2 magnet links plus drag-and-drop `.torrent` files with selective file downloading. Entering a catalog code (e.g. `ABC-123`) searches public indexers in parallel and ranks the **⚡ fastest source** by seeder count and swarm health. |
| **Web Resource & Feed Discovery** | Optional static and dynamic (Edge/Chrome CDP) web resource scraping, optional Scrapling worker support, and native RSS 2.0 / Media RSS / Atom / JSON Feed enclosure parsing. |
| **Reliable & Minimal** | Concurrent download queue, speed limiting, strong-ETag HTTP resume, retry, system tray background mode, `Ctrl + Enter` quick resolve, and both Portable and Setup Windows builds. |

### 🚀 Quick Start

1. Paste one or more URLs (one per line) in **New Download** and press `Ctrl + Enter` (or click **Fetch**).
2. Review resolved items:
   - **Media / Torrents**: Pick quality, format, or files, then click **Download** or **Download All**.
   - **X Profiles**: Click **One-Click Download All** to save all images and videos into `<Download Dir>\<Creator Folder>\`.
3. Monitor progress in **Tasks**, and configure download directory, proxy, concurrency, speed limit, and web scraping in **Settings**.

### 🛠️ Build & Package

#### Prerequisites
- **Run from source**: Windows x64 + Rust toolchain (2024 Edition)
- **Build release packages**: Go 1.26+ (for the BT helper). Python 3.12 + PyInstaller is only required if bundling the optional Scrapling worker.

#### Run
```powershell
cargo run --release
```

#### Build Release (`dist`)
```powershell
# Standard release (outputs JiuDown-安装版.exe & JiuDown-便携版.exe in dist/)
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1

# Optional: bundle Scrapling compatibility worker
uv venv --python 3.12 TEMP/scrapling-venv
uv pip install --python TEMP/scrapling-venv/Scripts/python.exe -r tools/scrape-worker/requirements-lock.txt
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1 -IncludeScrapling
```

> See [spec/README.md](spec/README.md) and [FUNCTIONS.md](FUNCTIONS.md) for engineering specifications and verification details.

---

## 📄 License

This project is licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) for details.  
Third-party upstream components (such as `anacrolix/torrent` under MPL-2.0, `scrapling` under BSD-3-Clause, and external runtime tools) retain their respective licenses.
