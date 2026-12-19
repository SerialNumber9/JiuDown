<div align="center">

<img src="resources/app.png" alt="JiuDown" width="128" height="128" />

# JiuDown

**结构化抓取媒体时，AI Agent 不必反复写脚本，直接调用 JiuDown CLI 即可。**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux%20%7C%20macOS-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

[English](README.md) | **简体中文**

</div>

---

> 试着对 Agent 说「列出这个网页上的视频清晰度和字幕，等我选好再下载。」

JiuDown 为 **Codex、Claude Code 和 DeepSeek Harness（dsh）** 提供原生插件。Antigravity 通过 Skills & Rules 加载同一份 [Skill](skills/jiudown/SKILL.md)。你也可以单独使用 Rust 命令行工具或 [Windows / Linux 桌面版](https://github.com/SerialNumber9/JiuDown/releases)。

![100 页网页短摘要的输入 token 减少 93.03%，输入与输出合计减少 85.96%](resources/token-usage-zh.svg)

**100 页网页短摘要实测，使用 JiuDown 相比使用 Codex 默认网页读取工具，同一模型的输入 token 减少 93.03%，输入与输出合计减少 85.96%。** 仅统计摘要调用，不含 Agent 调度和技能加载。

用 `read URL --article` 提取精简正文。加 `--query "主题"` 优先读取相关段落，信息不足时加 `--more` 扩大阅读范围。

## 安装到当前 Agent

在你想使用的 Agent 中发送下面这句话即可。

> 请按仓库根目录的 [SKILL.md](SKILL.md) 操作，将 https://github.com/SerialNumber9/JiuDown 只安装到当前 Agent，并验证 JiuDown 是否可用。

手动安装时，选择下方对应的入口即可。插件已包含 Skill，无需重复安装。

### Codex 原生插件

用仓库脚本安装后，新建会话即可输入 `$jiudown 列出这个页面上的视频`。短入口会引导 Codex 读取当前启用的插件说明。

下列 CLI 命令只安装原生插件，完整调用名为 `$jiudown:jiudown`。如需短入口，在目标目录不存在时将 [codex-shortcut.md](skills/jiudown/tools/codex-shortcut.md) 保存为 `$CODEX_HOME/skills/jiudown/SKILL.md`（默认 `~/.codex/skills/jiudown/SKILL.md`）。卸载插件后，请仅删除自己安装的短入口文件。

```sh
codex plugin marketplace add https://github.com/SerialNumber9/JiuDown.git
codex plugin add jiudown@jiudown-tools
codex plugin list -m jiudown-tools --json
```

### Claude Code 原生插件

本地仓库可将第一条命令替换为 `claude plugin marketplace add .`。在 Claude Code 中执行 `/reload-plugins` 后即可调用 `/jiudown:jiudown`。

```sh
claude plugin marketplace add https://github.com/SerialNumber9/JiuDown.git --sparse .claude-plugin skills
claude plugin install jiudown@jiudown-tools --scope user
claude plugin details jiudown
```

### DeepSeek Harness 原生插件

在目标 profile 中安装 JiuDown。桌面版使用以下命令，其他 profile 请替换 `desktop`。重新载入 profile 后即可调用 `jiudown`。无需另装独立 Skill。

```sh
dsh plugin --profile desktop add https://codeload.github.com/SerialNumber9/JiuDown/tar.gz/refs/heads/main
```

### Antigravity 原生注册

在仓库根目录运行下方命令。安装器将实体文件复制到 [Antigravity 官方全局目录](https://antigravity.google/docs/skills/) `~/.gemini/config/skills/jiudown/`，仅供 Antigravity App 和 CLI 使用。注册无需联网。打开 **Plugins → Installed → Skills & Rules** 查找 `/jiudown`。若列表已打开，在 Windows 上按 `Ctrl+R` 刷新窗口后重新展开列表。

- Windows `powershell -NoProfile -File skills/jiudown/tools/install-skill.ps1 -Agents antigravity`
- Linux / macOS `bash skills/jiudown/tools/install-skill.sh --agents antigravity`

### Windows x64 本地安装

已有仓库时，在根目录运行下方命令即可注册本地插件。按需将 `codex` 替换为 `claude` 或 `dsh`。选择 dsh 时可加 `-DshProfile NAME`。本地链接安装后请保留仓库。仅需独立 Skill 时加 `-SkillOnly`。

```powershell
powershell -NoProfile -File skills/jiudown/tools/install-skill-fast.ps1 -Agents codex
```

省略参数时，仅在能唯一识别当前会话时安装。只有用户明确要求同时安装时才传 `-Agents codex,dsh`。两个入口共享约 2.5 MB 的原生核心和同一份组件缓存。首次使用网页抓取、BT、媒体处理或主项目 CLI 时自动下载对应组件，并按仓库清单校验 SHA-256。加 `-Full` 可一次预装全部组件，合计约 270 MB。

`doctor` 返回 `native-lazy` 表示核心已就绪，`fully_installed` 表示所有组件均已落盘。Linux 和 macOS 继续使用已有本地 CLI 或 Python 3.9+ 静态模式。[安装和离线说明](skills/jiudown/README.md)

### 独立 Skill

其他兼容的 Agent 只需将 [skills/jiudown](skills/jiudown) 安装到自身的技能目录。根目录的 `SKILL.md` 是安装指南。Codex、Claude Code 和 dsh 也可在运行安装脚本时加上 `-SkillOnly`（PowerShell）或 `--skill-only`（Bash），跳过插件注册。

## ✨ 核心特性

| 模块 | 能力说明 |
| :--- | :--- |
| **视频与音频** | 先解析可用清晰度，再逐条选择画质、封装格式（`mp4` / `flv` / `mp3` / `wav` / 原始音视频）与声道；支持原生 HLS、DASH、MP4/WebM/MKV 直链与常见音频直链。 |
| **X 与 Pixiv 批量抓取** | 直接粘贴 X 博主主页（`https://x.com/<username>`）或 Pixiv 作品/画师（`https://www.pixiv.net/artworks/<pid>`、`pid:<id>`、`https://www.pixiv.net/users/<uid>`），批量提取原图与最高码率 MP4 视频，支持**一键全部下载**并自动按作者归类。X 公开内容默认免登录、无弹窗抓取；如需全量/受限内容，可通过内置 MV3 扩展（`extensions/jiudown-cookie-bridge`）+ `jiudown-cli x-auth --listen` 显式授权同步（强制一次性 Token、仅放行扩展来源、Windows DPAPI / Unix `0600` 保护）。 |
| **BitTorrent 与番号磁力检索** | 支持 BT v1 / 混合 / 纯 v2 磁力链与本地 `.torrent` 拖入，可勾选单文件下载；输入编号（如 `ABC-123`）自动多源并行检索磁力链，按做种/下载健康度智能推荐 **⚡ 最速下载源**。 |
| **网页资源与订阅抓取** | 支持静态网页资源发现、Edge/Chrome 动态渲染抓取、可选 Scrapling 兼容组件，以及 RSS 2.0 / Media RSS / Atom / JSON Feed 附件解析。 |
| **高速传输与低内存优化** | 动态分片窃取（Work-Stealing）+ 严格 `Content-Range` 与强 `ETag` 校验 + 固定缓冲定位写盘（`seek_write`/`write_at`）；全局 HTTP/2 自适应连接池 + AIMD 自适应并发；HLS/DASH 滑动窗口流式刷盘与 `-c copy` 零重编码；GUI 大列表分页渲染与托盘内存回收；提供安装版与便携版。 |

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
| **macOS x86_64** | ⚠️ 已通过 CI 编译（待真机 GUI 实测） | ✅ 已通过 CI 实测（`macos-15-intel`） | `macos-x86_64.tar.gz` |

## ⌨️ 独立原生 CLI（`jiudown-cli`）

`jiudown-cli` 是与桌面端共用同一套 Rust 核心的独立无窗口控制台程序（零 OpenGL/窗口内存开销，输出标准 JSON，适合脚本调用与 AI Agent 插件）：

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
