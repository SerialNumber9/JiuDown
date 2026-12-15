<div align="center">

# JiuDown

**A download plugin for AI agents. Read web pages, preview available files and save what you choose.**

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-0078D6.svg)](#)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](Cargo.toml)

**English** | [简体中文](README.zh-CN.md)

</div>

---

JiuDown provides native plugins for **Codex, Claude Code and DeepSeek Harness (dsh)**. Antigravity loads the same [Skill](skills/jiudown/SKILL.md) through its Skills & Rules list. You can also use the Rust CLI or the [Windows and Linux desktop app](https://github.com/SerialNumber9/JiuDown/releases) independently.

**More room for conversation.** Alpha 4 cuts the full skill instructions from 2,366 to 339 tokens and loads detailed options on demand. When you only need a title and cover, `--preview` also reduces what the tool sends back to the model.

> Try asking “List the video resolutions and subtitles on this page. Wait for me to choose before downloading.”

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

## How much context do instructions and tool results use?

- **When the skill loads**, the agent gets common operations first and consults the [command reference](skills/jiudown/references/commands.md) for detailed options as needed. Measured with `o200k_base`, the full Alpha 4 `SKILL.md` uses 2,027 fewer tokens than Alpha 3 (85.7%), even with full resource discovery. For integrations that load only the body, the count fell from 2,217 to 290 tokens.
- **When a page returns**, `read --preview` skips the resource list if you only need the title and cover. For the ten matched pages in this retest, responses fell from 5,688 to 830 tokens, saving 4,858 tokens (85.4%).

For example, assume Codex loads the full command’s instructions once and retains all ten results. The old instructions plus full results used 8,054 tokens. The shorter instructions plus previews used 1,169. **That leaves 6,885 more tokens** for conversation history, code and follow-up work. Opening reference files consumes additional context. Actual usage depends on how the client retains or compresses history.

### Title and cover only

From `skills/jiudown`, run the following command with Python 3.9+ installed. No third-party Python packages are required.

```sh
bash scripts/jiudown.sh read "https://www.youtube.com/watch?v=jNQXAC9IVRw" --preview
```

### Local retest with shorter instructions

**With preview mode held constant, shorter instructions reduced estimated input by 63.19%–63.42% across ten pages.** We distributed 13 public URLs across four local installs and requested HTML, full results and previews separately. Ten titles and non-placeholder preview URLs matched. Three pages had no usable cover. Full responses totaled 5,688 tokens for the ten matches, compared with 830 for previews. Both columns use the same preview responses and one instruction load per session.

| Entry | Previous instructions + previews | Short instructions + previews | Reduction |
| --- | ---: | ---: | ---: |
| Codex | 3,196 | 1,169 | 63.42% |
| Codex `$jiudown` | 3,314 | 1,220 | 63.19% |
| Claude Code | 3,047 | 1,120 | 63.24% |
| DSH | 3,047 | 1,120 | 63.24% |
| Antigravity | 3,196 | 1,169 | 63.42% |

Estimates use the `o200k_base` method below, shared tool outputs and per-entry instruction lengths. Alpha 4 (plugins 0.2.4) includes the shorter instructions and reuses the Alpha 3 runtime. This local test does not measure built-in browsing tools or billing.

### Alpha 3 release baseline

**Alpha 3 preview mode reduced tool output by 85.31% in this test.** We requested the same 13 public URLs separately with the updated native Windows `read` and Python `read --preview`. Both returned all 13 titles. Totals include only the 10 URLs whose titles and preview URLs matched the page snapshots.

| Site | Matched / tested | Full output | Preview output | Savings |
| --- | ---: | ---: | ---: | ---: |
| X | 3/3 | 2,662 | 228 | 91.44% |
| Pixiv | 2/4 | 1,699 | 144 | 91.52% |
| Bilibili | 2/3 | 877 | 239 | 72.75% |
| YouTube | 3/3 | 413 | 219 | 46.97% |
| Total | 10/13 | 5,651 | 830 | 85.31% |

Two Pixiv URLs supplied only logos and one Bilibili URL a transparent cover. Preview mode returned `image: null` for all three. Two of the four Pixiv URLs were language variants of one artwork. No images were downloaded. Across all 13 URLs the totals were 7,546 and 999 tokens.

**Estimates by integration**　We added one instruction load to each ten-page total from the shared scripts. Codex and Antigravity use the full skill file, Claude Code and DSH the body, and the Codex shortcut also includes its forwarding instructions.

| Entry | Instructions | Full total | Preview total | Savings |
| --- | ---: | ---: | ---: | ---: |
| Codex | 2,366 | 8,017 | 3,196 | 60.13% |
| Codex `$jiudown` | 2,484 | 8,135 | 3,314 | 59.26% |
| Claude Code | 2,217 | 7,868 | 3,047 | 61.27% |
| DSH | 2,217 | 7,868 | 3,047 | 61.27% |
| Antigravity | 2,366 | 8,017 | 3,196 | 60.13% |

Measured on 2026-12-15 with `o200k_base` on complete final JSON responses including the copyright notice. Two failed attempts, system prompts, history and model replies are excluded. Use full `read` for resource lists. These estimates do not measure provider billing.

<details>
<summary>Earlier tests and HTML comparisons</summary>

### Earlier four-integration baseline · 2026-12-15

**5 of 13 public URLs passed across all four integrations.** The task was to extract the page title and preview image URL. Token totals include only passing URLs, counted once each.

| Page | Passed / tested | Full HTML | Full JiuDown JSON | Title and image URL only |
| --- | ---: | ---: | ---: | ---: |
| X profiles | 3 / 3 | 177,775 | 2,637 | 123 |
| Bilibili videos | 2 / 3 | 136,497 | 877 | 169 |
| Pixiv artworks | 0 / 4 | — | — | — |
| YouTube videos | 0 / 3 | — | — | — |
| Total | 5 / 13 | 314,272 | 3,514 | 292 |

Across those five pages, full JSON used **98.88% fewer tokens** than HTML, but about **12 times** as many as compact two-field JSON. Filter locally if you only need those fields. The estimates below add instruction costs to full JSON and compare against full HTML.

| Entry point | Savings with one load | Savings with a load per page |
| --- | ---: | ---: |
| Codex `$jiudown:jiudown` | 98.17% | 95.32% |
| Codex `$jiudown` | 98.13% | 95.13% |
| Claude Code | 98.20% | 95.47% |
| DSH | 98.20% | 95.47% |
| Antigravity | 98.19% | 95.40% |

**Checks**　The four installed packages made 52 native Windows static `read` calls. We fetched comparison HTML separately without login. All four titles had to match the reference exactly and all resource lists had to include its non-placeholder preview URL. We checked avatars on X and covers on Bilibili without downloading media. One Bilibili cover was transparent. Four Pixiv URLs covered three works, with localized titles and some site logos. All three YouTube reference pages lacked preview metadata and native reads found no resources.

Independent requests can receive different responses. The instruction estimates and `o200k_base` counting rules below apply here too. We did not measure built-in browsing tools, retries or actual billing. This small mixed sample cannot establish average savings across sites.

### Synthetic pages · Python static mode

**Estimated input fell by 30.7%–31.4% when one session reused the instructions across nine pages.** Loading them again for every page increased input by 23.9%–30.0%. Most savings came from filtering out unrelated script data.

| Entry point | Instruction tokens per load | Savings with one load | Savings with a load per page |
| --- | ---: | ---: | ---: |
| Codex `$jiudown:jiudown` | 2,240 | 31.1% | -26.6% |
| Codex `$jiudown` | 2,358 | 30.7% | -30.0% |
| Claude Code | 2,145 | 31.4% | -23.9% |
| DSH | 2,145 | 31.4% | -23.9% |
| Antigravity | 2,187 | 31.2% | -25.1% |

Negative savings mean more tokens. Comparing only raw HTML with the full `read` JSON response, input fell from 31,055 to 19,164 tokens (38.3%). Each row totals three synthetic pages.

| Page type | HTML | JSON | Savings |
| --- | ---: | ---: | ---: |
| Script-heavy, 6 images per page | 26,213 | 1,362 | 94.8% |
| Compact, 3 images per page | 453 | 816 | −80.1% |
| Galleries, 30–160 images per page | 4,389 | 16,986 | −287.0% |

Per-image metadata adds overhead in galleries. A tool returning only titles and absolute URLs could use less input. Compact JSON for those fields took just 5,724 tokens across the nine pages.

**Scope (2026-12-15)**　All 36 Python static reads across four agent packages matched the expected titles and image URLs. The Windows native preflight timed out and was excluded. We used `o200k_base` and compared aggregate counts against sending full HTML to the model. We estimated instruction costs using the full Codex and Antigravity skill files and the Claude Code and DSH bodies. The Codex shortcut adds 118 tokens. Estimates exclude system prompts, tool calls, replayed history, caching and model replies. They do not measure provider billing or built-in browsing tools.

</details>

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
