<div align="center">

# JiuDown

**面向 AI Agent 的下载插件。读取网页、列出可下载资源，按需保存到本地。**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

[English](README.md) | **简体中文**

</div>

---

JiuDown 为 **Codex、Claude Code 和 DeepSeek Harness（dsh）** 提供原生插件。Antigravity 通过 Skills & Rules 加载同一份 [Skill](skills/jiudown/SKILL.md)。你也可以单独使用 Rust 命令行工具或 [Windows / Linux 桌面版](https://github.com/SerialNumber9/JiuDown/releases)。

**为对话留出更多上下文。** Alpha 4 将技能说明全文从 2,366 缩至 339 token，详细参数按需查阅。只需要标题和封面时，`--preview` 还能减少回传给模型的内容。

> 试着对 Agent 说「列出这个网页上的视频清晰度和字幕，等我选好再下载。」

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

## 技能说明和工具结果各占多少上下文？

- **加载技能时**，Agent 先读取常用操作，遇到复杂参数再查[命令参考](skills/jiudown/references/commands.md)。按 `o200k_base` 计，Alpha 4 的 `SKILL.md` 全文比 Alpha 3 少 2,027 token（85.7%）。即使使用完整读取模式，这部分节省也依然存在。只加载正文的入口从 2,217 降至 290 token。
- **读取网页后**，如果只需要标题和封面，`read --preview` 可以省去完整资源列表。本次复测的 10 个有效页面合计从 5,688 降至 830 token，少了 4,858 token（85.4%）。

以 Codex 完整命令为例，假设技能说明只加载一次、10 页结果都保留在对话中，旧说明加完整结果占 8,054 token，新说明加预览结果占 1,169 token。**两项合计腾出 6,885 token**，可留给对话历史、代码和后续任务。按需查阅的参考文档会额外占用上下文。实际占用取决于客户端如何保留或压缩历史。

### 只取标题和封面

在 `skills/jiudown` 目录运行以下命令。需要 Python 3.9+，无需额外依赖。

```powershell
powershell -NoProfile -File scripts/jiudown.ps1 read "https://www.youtube.com/watch?v=jNQXAC9IVRw" --preview
```

### 精简技能说明后的本地复测

**固定使用预览模式，精简说明让 10 页合计输入减少 63.19%–63.42%。** 在四个本地安装目录间分配 13 个公开地址，每个地址分别请求完整 HTML、完整读取和预览。10 项标题与非占位预览 URL 均匹配，另 3 项无有效封面。对这 10 项，完整 JSON 共 5,688 token，预览 JSON 共 830 token。下表固定使用同一批预览输出，每个会话只加载一次说明。

| 入口 | 旧说明 + 预览 | 新说明 + 预览 | 减少 |
| --- | ---: | ---: | ---: |
| Codex | 3,196 | 1,169 | 63.42% |
| Codex `$jiudown` | 3,314 | 1,220 | 63.19% |
| Claude Code | 3,047 | 1,120 | 63.24% |
| DSH | 3,047 | 1,120 | 63.24% |
| Antigravity | 3,196 | 1,169 | 63.42% |

按下文的 `o200k_base` 口径估算。各行共用工具输出，按入口计算说明长度。Alpha 4（插件 0.2.4）采用精简版说明，运行组件沿用 Alpha 3。未测客户端内置网页工具或实际账单。

### Alpha 3 发布时的基线

**Alpha 3 实测，精简模式减少了 85.31% 的工具输出。** 用新版 Windows 原生 `read` 和 Python `read --preview` 分别请求相同的 13 个公开地址。两者都返回了 13 个标题。下表只统计标题和预览地址均与页面快照相符的 10 项。

| 站点 | 有效 / 测试 | 完整输出 | 精简输出 | 节省 |
| --- | ---: | ---: | ---: | ---: |
| X | 3/3 | 2,662 | 228 | 91.44% |
| Pixiv | 2/4 | 1,699 | 144 | 91.52% |
| B 站 | 2/3 | 877 | 239 | 72.75% |
| YouTube | 3/3 | 413 | 219 | 46.97% |
| 合计 | 10/13 | 5,651 | 830 | 85.31% |

两个 Pixiv 地址只有站点标志，一个 B 站地址只有透明封面，精简模式均返回 `image: null`。Pixiv 的四个地址中有两个是同一作品的语言版本。未下载图片。计入全部 13 个地址时，输出为 7,546 和 999 token。

**各入口估算**　下表在上述 10 项的输出上加计一次当前版本的技能说明。各端共用同一套脚本。Codex 和 Antigravity 按完整文件计，Claude Code 和 DSH 按正文计，Codex 短入口另计转发说明。

| 入口 | 说明 | 完整模式合计 | 精简模式合计 | 节省 |
| --- | ---: | ---: | ---: | ---: |
| Codex | 2,366 | 8,017 | 3,196 | 60.13% |
| Codex `$jiudown` | 2,484 | 8,135 | 3,314 | 59.26% |
| Claude Code | 2,217 | 7,868 | 3,047 | 61.27% |
| DSH | 2,217 | 7,868 | 3,047 | 61.27% |
| Antigravity | 2,366 | 8,017 | 3,196 | 60.13% |

2026-12-15，用 `o200k_base` 统计最终成功响应的完整 JSON，含版权提示。两次失败重试、系统提示、历史回传和模型回复未计入。精简模式只返回标题和预览地址等必要信息，需要完整资源清单时仍应使用 `read`。这些估算不能直接换算为各平台账单。

<details>
<summary>历史测试与 HTML 对照</summary>

### 修复前的四端基线 · 2026-12-15

**13 个公开地址中，5 个通过了四端核对。** 任务是提取页面标题和预览图地址。以下 token 数仅统计通过的地址，每个地址计一次。

| 页面 | 通过 / 测试 | 完整 HTML | JiuDown 完整 JSON | 仅标题和图片地址 |
| --- | ---: | ---: | ---: | ---: |
| X 个人主页 | 3 / 3 | 177,775 | 2,637 | 123 |
| B 站视频 | 2 / 3 | 136,497 | 877 | 169 |
| Pixiv 作品 | 0 / 4 | — | — | — |
| YouTube 视频 | 0 / 3 | — | — | — |
| 合计 | 5 / 13 | 314,272 | 3,514 | 292 |

在这 5 页上，完整 JSON 比 HTML 少 **98.88%**，但约为两字段精简 JSON 的 **12 倍**。若只要标题和预览图，优先在本地筛选字段。下表在完整 JSON 上加计技能说明，仍以完整 HTML 为基线。

| 入口 | 5 页只加载一次 | 每页重新加载 |
| --- | ---: | ---: |
| Codex `$jiudown:jiudown` | 98.17% | 95.32% |
| Codex `$jiudown` | 98.13% | 95.13% |
| Claude Code | 98.20% | 95.47% |
| DSH | 98.20% | 95.47% |
| Antigravity | 98.19% | 95.40% |

**核对方法**　四个安装包共执行 52 次 Windows 原生静态 `read`。独立匿名请求获取对照 HTML，要求四端标题完全一致且资源列表均包含对应的非占位预览图 URL。X 取头像，B 站取封面。未下载媒体。B 站有一张透明占位图。Pixiv 的 4 个地址覆盖 3 件作品，标题受语言影响，部分图片为站点标志。YouTube 的 3 次页面对照都缺少预览图元数据，原生读取也未找到资源。

两条路径分别请求网站，响应可能不同。下文的说明开销和 `o200k_base` 计数规则同样适用于此测试。未测各客户端内置浏览工具、失败重试或实际计费。样本少且用途不同，不能据此推算所有网站的平均节省量。

### 合成网页 · Python 静态模式

**同一会话连续处理 9 页，估算少输入 30.7%–31.4%。** 如果每页都重新加载技能说明，反而多输入 23.9%–30.0%。收益主要来自过滤与任务无关的脚本数据。

| 调用入口 | 每次加载说明（token） | 9 页只加载一次 | 每页重新加载 |
| --- | ---: | ---: | ---: |
| Codex `$jiudown:jiudown` | 2,240 | 31.1% | -26.6% |
| Codex `$jiudown` | 2,358 | 30.7% | -30.0% |
| Claude Code | 2,145 | 31.4% | -23.9% |
| DSH | 2,145 | 31.4% | -23.9% |
| Antigravity | 2,187 | 31.2% | -25.1% |

负值表示增加。只比较原始 HTML 和 `read` 返回的完整 JSON，合计从 31,055 降至 19,164 token（减少 38.3%）。各类页面分别合计如下。

| 合成页面（每类 3 页） | HTML | JSON | 节省比例 |
| --- | ---: | ---: | ---: |
| 含大量脚本数据，每页 6 张图 | 26,213 | 1,362 | 94.8% |
| 精简页，每页 3 张图 | 453 | 816 | −80.1% |
| 图库，每页 30–160 张图 | 4,389 | 16,986 | −287.0% |

图库的逐项元数据会增加开销。如果已有工具能只返回标题和绝对链接，本组精简 JSON 仅需 5,724 token，比完整结果更省。

**测量范围（2026-12-15）**　分别运行四个安装包的 Python 静态读取脚本，36 次均核对了标题和全部图片 URL。Windows 原生抓取预试超时，未计入。统一用 `o200k_base` 计数，节省比例按总量计算，基线为把完整 HTML 交给模型。说明开销按 Codex 和 Antigravity 的技能文件、Claude Code 和 DSH 的正文估算，Codex 短入口另加 118 token。未计入系统提示、工具调用、历史重传、缓存及模型回复。以上为合成样本的输入估算，不能代表各客户端实际账单或内置网页工具的表现。

</details>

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
