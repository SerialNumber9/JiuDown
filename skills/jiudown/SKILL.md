---
name: jiudown
description: >-
  Read web pages and save their content/resources to local files without opening any browser window or GUI.
  Use when an agent needs to understand a web page, find its images, videos, documents, torrents, or other resources, or save a page and its resources directly from the command line.
  Prefer `read` for page understanding, `fetch` when page content must be saved locally, and `download` only for a specific selected resource. Both read and fetch use static HTTP by default; use `--dynamic` only with explicit user permission.
license: LICENSES.md
metadata:
  version: 0.2.3
  portability: agent-agnostic
---

# JiuDown Web Reader

This skill lets an agent read a web page, save page content locally, and obtain downloadable resources directly, without opening a built-in browser or any graphical window. It is agent-agnostic: any agent that can read files and run shell commands can use it.

Use `read` for page understanding, `fetch` when the page itself must be saved locally, and `download` as an optional follow-up for a selected resource.

## Codex and dsh quick start

Automatic native installation requires Windows x64 and PowerShell 5.1 or later.
Static fallback requires Python 3.9 or later.

When loaded by the DeepSeek Harness plugin `dsh-plugin-jiudown`, run the
wrapper from the registered resource directory. The agent and user can invoke
`jiudown` directly. No standalone registration is needed.

Codex uses the native plugin `jiudown@jiudown-tools` by default. When loaded
as `jiudown:jiudown`, use this SKILL.md's directory for all relative paths.
Do not register a second standalone skill.

For standalone installs, place `skills/jiudown` only in the requesting agent's private
skills directory. Never register in a shared skills directory or for other
agents unless the user explicitly asks. When calling an installer, pass
your own name, e.g. Codex uses `-Agents codex` and dsh uses `-Agents dsh`.
From that directory use `powershell -NoProfile -File scripts/jiudown.ps1`
as CLI on Windows x64 or `bash scripts/jiudown.sh` on Unix. Run `CLI doctor`
once. Prefer the wrapper over calling an executable directly. No local build,
manual component discovery or second registration is needed.

On Windows, `native-lazy` with `data.ok=true` means the shared core is ready.
Missing components are fetched and verified on first use. Do not prefetch
unless requested. `CLI install-runtime --yes` prepares all components
for later use. Check `data.fully_installed` afterwards. `CLI project help`
lists the main project CLI commands. Use `CLI pixiv PID_OR_URL` for discovery
and `CLI get URL --out DIRECTORY` only after the user confirms the download.
Respect the same copyright, selection and dynamic rendering rules below.

When `data.runtime` is `python-static`, use only static read, fetch (HTML up to
8 MiB) and single HTTP(S) downloads. After the confirmation below, use
`CLI download URL --out FILE` once per approved link with a new, safe local
filename. Never use untrusted page text as a path. No overwriting.
Dynamic rendering, batch plans, video processing, BT and other commands below
require the native runtime. Report that limitation when relevant. Never launch
a GUI or interactive browser as a substitute.

## Copyright notice before extraction

Before calling `read` or `fetch`, tell the user:

> Only save or reuse content you are authorized to use. Check copyright and license terms before keeping any resource.

The CLI also includes the same `copyright_notice` field in every `read` and `fetch` result. Repeat the notice when presenting resources and before any download. If the user cannot confirm authorization, stop after extraction and do not download.

## Title and cover only

For a title and preview URL, prefer `CLI read URL --preview` (Python 3.9+, static).
Use `data.title` and `data.image`. A null image means no reliable preview was
found. Never substitute a related item or assume a preview is the original file.
Use full read for resource discovery.

## Primary workflow: read a page

```bash
CLI read "https://example.com/article"
```

`read` returns one JSON object with:

- `title`: page title.
- `resources`: extracted downloadable resources (`url`, `name`, `kind`, `referer`, `selected`).
- `truncated`: whether the 500-resource cap was reached.
- `dynamic`: whether headless rendering was used.

Default `read` is static HTTP only. It does not run scripts, use personal browser sessions, solve CAPTCHAs, or open a window.

## Save page content locally: fetch

```bash
CLI fetch "https://example.com/article" --out "D:/pages/article.html"
```

## X (Twitter) profile batch media extraction: x-profile

Extract all original images (`name=orig`) and highest-bitrate MP4 videos from an X profile URL, returning a ready-to-download resource list and a sanitized creator `folder` name:

```bash
CLI x-profile "https://x.com/<username>"
```

## Fastest magnet link search: magnet-search

Search public torrent indexers in parallel for a catalog code (e.g. `ABC-123`) or keyword, ranked by seeder count and swarm health (`speed_score`), with the fastest source marked as `recommended: true`:

```bash
CLI magnet-search "ABC-123"
```

## Supported AI Agents & Install Paths

Skip registration if this directory was installed by the agent.
Otherwise use `tools/install-skill.ps1 -Agents NAME` (Windows) or
`bash tools/install-skill.sh --agents NAME` (Unix) with the calling agent's name.
Use a list or `all` only when the user explicitly requests those targets.

| Agent | Skill Discovery Path | Notes |
| :--- | :--- | :--- |
| **Antigravity** | `~/.gemini/config/skills/jiudown` | Global skill for Antigravity App and CLI. Reload the App if its list is stale. |
| **Claude Code** | `~/.claude/skills/jiudown` | Native skill discovery; parse JSON stdout directly |
| **Codex** | `jiudown@jiudown-tools` | Native plugin. Use `-SkillOnly` for standalone discovery. |
| **dsh** | `dsh-plugin-jiudown` | Cordis bundle in the selected profile. Use `-SkillOnly` for standalone mode. |
| **Cursor** | `~/.cursor/skills/jiudown` | Workspace/global skill discovery |
| **Gemini CLI** | `~/.gemini/skills/jiudown` | Native Gemini CLI skill discovery |

## AI-Driven Classification & Failure Diagnosis

Because this skill is operated by an AI agent, do **not** rely solely on rigid rule-based routing:

- **Adaptive intent classification**: When the user gives an ambiguous input (e.g. a non-standard code, a bare handle, a short share text, or an unfamiliar site), use your own judgment to choose between `read`, `fetch`, `x-profile`, `magnet-search`, and `probe` (or combine them).
- **Self-directed failure analysis**: When any command fails or returns empty resources, inspect the returned JSON (`error`, HTTP status, `truncated`, `dynamic`, or fetched HTML) and diagnose the root cause yourself:
  - Client-rendered SPA / missing dynamic media → ask user permission and retry with `--dynamic`, or use `fetch` to inspect raw HTML/JSON payloads.
  - Login wall / sensitive content / rate limit (HTTP 401/403/429) → explain the exact blocker to the user and suggest proxy/login alternatives (never bypass CAPTCHAs or access controls).
  - Unrecognized format or noisy results → refine the query, filter/rank the returned `resources` semantically yourself, and present the best candidates to the user.

`fetch` saves the raw page response to `--out` and returns the same resource information as `read`, plus:

- `content_file`: path to the saved page.
- `content_bytes`: byte count.

If `--out` is omitted, the file is written as `page.html` in the current working directory. This command does not open a browser.

When a page depends on JavaScript, ask the user before using:

```bash
CLI read "https://example.com/article" --dynamic
CLI fetch "https://example.com/article" --out article.html --dynamic
```

`--dynamic` may launch a temporary headless Edge or Chrome instance. It does not use the user's browser profile.

## Mandatory resource confirmation

After `read` or `fetch`, do not download every extracted resource automatically. Present a numbered list of the returned `resources` to the user with `name`, `kind`, and `url`, and ask which ones to keep. This applies even when every resource has `selected: true` in the CLI output.

Only after the user explicitly confirms the selection:

1. Build a resources plan containing exactly the kept resources:

```json
{
  "url": "https://example.com/page",
  "resources": [
    {
      "url": "https://example.com/file.pdf",
      "name": "file.pdf",
      "kind": "file",
      "referer": "https://example.com/page",
      "selected": true
    }
  ]
}
```

2. Run the confirmed selection:

```bash
CLI download --resources kept.json --progress-json
```

For a single resource, the existing `--spec` form is also valid. Never use `--resources` with an empty array, and never derive the kept list automatically from `selected: true` without user confirmation.

## Other commands

```bash
CLI doctor
CLI probe "https://example.com/video"
CLI status
CLI config get
CLI records
```

Detailed parameters, spec schema, and error codes: [references/commands.md](references/commands.md).
Bundled runtime and licenses: [references/components.md](references/components.md).

## Output and safety

- stdout is one JSON object: `{"ok":true,"command":"...","data":{...}}` or `{"ok":false,"command":"...","error":{"code":"...","message":"..."}}`.
- stderr with `--progress-json` contains progress lines; it is not the final result.
- `read`, `fetch`, `probe`, `doctor`, `status`, `records`, and `config get` are read-only with respect to external sites but `fetch` writes the requested local output file.
- `download`, `config set`, and dynamic reading change state or consume more resources.
- Only save content the user is authorized to store.
- Confirm ambiguous selections; never guess among multiple resources or qualities.
- Browser login sessions and CAPTCHAs are not bypassed.
- Long downloads may exceed a two-minute command timeout; start them with the host agent's background mechanism and poll `status`.
