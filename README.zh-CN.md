<div align="center">

# JiuDown

**面向 AI Agent 的原生 CLI 下载器与 Skill（附可选 Windows / Linux 桌面 GUI），基于 Rust 构建**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

[English](README.md) | **简体中文**

</div>

---

当用户要求从 GitHub 安装 JiuDown 时，Agent 默认安装 [Skill](skills/jiudown/SKILL.md)。用户明确要求桌面版时再安装桌面程序。

### Codex 快速安装

在 Codex 中发送下面这句话即可。只需要 Python 3.9+ 标准库。

> 请用 skill-installer 安装 https://github.com/SerialNumber9/JiuDown/tree/main/skills/jiudown，在安装目录运行SKILL.md 中的 doctor 验证静态模式。无需编译或下载额外组件。

- Windows `powershell -NoProfile -File scripts/jiudown.ps1 doctor`
- Linux / macOS `bash scripts/jiudown.sh doctor`

静态模式支持读取网页、保存 HTML 和直链下载。动态渲染、视频处理和 BT 需要额外的原生组件。已通过 Codex 安装的用户无需再运行链接脚本。

### dsh 快速安装（预构建技能包）

从最新 GitHub Release 下载预构建技能包并注册给 dsh：一次下载加一次解压，不需要 Rust 工具链，也不需要 cargo 编译。

```powershell
powershell -ExecutionPolicy Bypass -File skills/jiudown/tools/install-skill-fast.ps1 -Agents dsh
```

加 `-Lite` 可下载体积减半的只读技能包（`JiuDown-skill-windows-x64-lite.zip`，仅静态 `read` / `fetch`）。

### 其他 Agent 或本地开发

> ```powershell
> # Windows（默认安装到全部主流 Agent，也可用 -Agents antigravity,claude,codex,dsh 指定）
> powershell -ExecutionPolicy Bypass -File skills/jiudown/tools/install-skill.ps1
> ```
> ```bash
> # Linux / macOS（默认安装到全部主流 Agent，也可用 --agents antigravity,claude,codex,dsh 指定）
> bash skills/jiudown/tools/install-skill.sh
> ```
> 面向普通用户的 **Windows / Linux 发行包** 请前往 [GitHub Releases](https://github.com/SerialNumber9/JiuDown/releases) 下载。

## ✨ 核心特性

| 模块 | 能力说明 |
| :--- | :--- |
| **视频与音频** | 先解析可用清晰度，再逐条选择画质、封装格式（`mp4` / `flv` / `mp3` / `wav` / 原始音视频）与声道；支持原生 HLS、DASH、MP4/WebM/MKV 直链与常见音频直链。 |
| **X 与 Pixiv 批量抓取** | 直接粘贴 X 博主主页（`https://x.com/<username>`）或 Pixiv 作品/画师（`https://www.pixiv.net/artworks/<pid>`、`pid:<id>`、`https://www.pixiv.net/users/<uid>`），批量提取全部原图与最高码率 MP4 视频，支持**一键全部下载**并自动按作者归类到独立子文件夹。 |
| **BitTorrent 与番号磁力检索** | 支持 BT v1 / 混合 / 纯 v2 磁力链与本地 `.torrent` 拖入，可勾选单文件下载；输入编号（如 `ABC-123`）自动多源并行检索磁力链，按做种/下载健康度智能推荐 **⚡ 最速下载源**。 |
| **网页资源与订阅抓取** | 支持静态网页资源发现、Edge/Chrome 动态渲染抓取、可选 Scrapling 兼容组件，以及 RSS 2.0 / Media RSS / Atom / JSON Feed 附件解析。 |
| **可靠传输与极简体验** | 支持队列并发、限速、断点续传（强 ETag 校验）、失败重试、系统托盘后台下载、`Ctrl + Enter` 快捷解析与便携/安装双版本分发。 |

## 🚀 桌面端 GUI 使用指南

1. **启动应用**：从 [GitHub Releases](https://github.com/SerialNumber9/JiuDown/releases) 下载 `Setup.exe`（安装版）或 `Portable.exe`（便携版）直接打开。
2. **添加链接**（在左侧 **「新建下载」**）：
   - 粘贴一个或多个链接（每行一条），支持主流视频/音频站、直链、`magnet:?`、`thunder://`、`ipfs://`、X 博主主页（`https://x.com/<username>`）、B 站 `BV`/`av` 号或番号（如 `ABC-123`）。
   - 也可以直接把本地 `.torrent` 种子文件拖入输入框。
   - 按 `Ctrl + Enter` 或点击 **「获取」** 开始解析。
3. **选择并下载**：
   - **音视频 / 种子**：按需选择清晰度、封装格式（`mp4`/`flv`/`mp3`/`wav`/原始流）或勾选文件，点击 **「下载」** 或 **「全部下载」**。
   - **X 博主主页**：点击 **「一键全部下载」**，该博主的全部原图和 MP4 视频将自动保存到 `<下载目录>\<博主文件夹>\`。
4. **管理任务与设置**：
   - 在 **「下载任务」** 中查看实时进度与速度，支持 **暂停 / 继续**、失败重试和打开输出目录。
   - 在 **「设置」** 中可切换 **界面语言（简体中文 / English）**、保存目录、并发数（最高 16）、限速、代理、字幕/封面嵌入以及完成后自动打开目录。

## 🖥️ 平台适配情况

| 平台 | 桌面端 GUI（`jiudown`） | 独立原生 CLI（`jiudown-cli`） | Release 发行包 |
| :--- | :--- | :--- | :--- |
| **Windows x64** | ✅ 已实测 | ✅ 已实测 | `Setup.exe` / `Portable.exe` |
| **Linux x86_64** | ✅ 已实测（Ubuntu X11/Wayland + D-Bus 托盘） | ✅ 已实测 | `linux-x86_64.tar.gz` |
| **macOS** | ⚠️ 已做 Unix 源码适配（未实机测试） | ⚠️ 已做 Unix 源码适配（未实机测试） | 需从源码编译 |

## ⌨️ 独立原生 CLI（`jiudown-cli`）

`jiudown-cli` 是与桌面端共用同一套 Rust 核心的独立无窗口控制台程序（零 OpenGL/窗口内存开销，输出标准 JSON，适合脚本调用与 AI Agent Skill）：

```bash
# 编译独立 CLI
cargo build --release --bin jiudown-cli

# 查看可用命令与参数
jiudown-cli help

# 检查下载核心与运行环境
jiudown-cli doctor

# 解析任意链接、番号、thunder/qqdl/flashget/IPFS 或种子
jiudown-cli probe "https://example.com/video.mp4"

# 批量提取 X 博主主页全部原图与最高码率 MP4
jiudown-cli x-profile "https://x.com/<username>"

# 提取 Pixiv 单作品（链接或 pid:<id>）或画师主页全部原图
jiudown-cli pixiv "pid:12345678"
jiudown-cli pixiv "https://www.pixiv.net/users/<uid>"

# 番号多源并行检索最速磁力链
jiudown-cli magnet-search "ABC-123"

# 解析并直接下载到指定目录（支持 --proxy）
jiudown-cli get "https://example.com/file.zip" --out "./downloads"
```

## 🛠️ 从源码运行与打包

### 环境要求
- **运行**：Windows x64 + Rust 工具链（2024 Edition）
- **打包发布包**：额外需要 Go 1.26+（用于构建 BT 辅助组件）；如需内置 Scrapling 兼容组件，还需 Python 3.12 + PyInstaller。

### 本地运行
```powershell
cargo run --release
```

### 构建发布包（`dist`）
```powershell
# 标准发布包（生成 JiuDown-安装版.exe 与 JiuDown-便携版.exe）
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1

# 可选：包含 Scrapling 兼容组件
uv venv --python 3.12 TEMP/scrapling-venv
uv pip install --python TEMP/scrapling-venv/Scripts/python.exe -r tools/scrape-worker/requirements-lock.txt
powershell -ExecutionPolicy Bypass -File tools/build_dist.ps1 -IncludeScrapling
```

> 完整功能清单见 [FUNCTIONS.md](FUNCTIONS.md)。

## 📄 开源协议

本项目基于 **Apache License 2.0** 开源，详见 [LICENSE](LICENSE)。  
所使用的第三方上游组件（如 MPL-2.0 协议的 `anacrolix/torrent`、BSD-3-Clause 协议的 `scrapling` 以及外部运行时工具）各自保留其原有开源协议。
