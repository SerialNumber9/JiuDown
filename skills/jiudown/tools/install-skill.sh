#!/usr/bin/env bash
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="jiudown"
FORCE=0
SKILL_ONLY=0
DSH_PROFILE=desktop
AGENTS="auto"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dsh-profile)
      DSH_PROFILE="${2:?--dsh-profile requires a profile name}"
      [[ "$DSH_PROFILE" =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$ ]] || exit 1
      shift 2
      ;;
    --skill-only)
      SKILL_ONLY=1
      shift
      ;;
    --force|-f)
      FORCE=1
      shift
      ;;
    --agents|-a)
      AGENTS="${2:?--agents requires a target}"
      shift 2
      ;;
    --help|-h)
      echo "Usage: $0 [--agents auto|all|antigravity,claude,codex,dsh,cursor,gemini] [--force] [--skill-only] [--dsh-profile NAME]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [[ ! -f "${REPO}/SKILL.md" ]]; then
  echo "Not a skill directory: ${REPO}" >&2
  exit 1
fi

link_skill() {
  local link_path="$1"
  local target_path="$2"
  if [[ -L "$link_path" || -e "$link_path" ]]; then
    if [[ -L "$link_path" ]]; then
      rm "$link_path"
    elif [[ $FORCE -eq 1 ]]; then
      rm -rf "$link_path"
    else
      echo "$link_path already exists; pass --force to replace it" >&2
      exit 1
    fi
  fi
  mkdir -p "$(dirname "$link_path")"
  ln -s "$target_path" "$link_path"
}

if [[ "$AGENTS" == "auto" ]]; then
  SELECTED=()
  [[ -n "${CODEX_THREAD_ID:-}${CODEX_SESSION_ID:-}" ]] && SELECTED+=(codex)
  [[ -n "${DSH_SESSION_ID:-}${DSH_THREAD_ID:-}" ]] && SELECTED+=(dsh)
  [[ -n "${CLAUDECODE:-}${CLAUDE_CODE_SESSION_ID:-}" ]] && SELECTED+=(claude)
  [[ -n "${CURSOR_AGENT:-}${CURSOR_TRACE_ID:-}" ]] && SELECTED+=(cursor)
  [[ -n "${GEMINI_CLI:-}${GEMINI_SESSION_ID:-}" ]] && SELECTED+=(gemini)
  [[ -n "${ANTIGRAVITY_SESSION_ID:-}" ]] && SELECTED+=(antigravity)
  if (( ${#SELECTED[@]} != 1 )); then
    echo "Cannot identify a single calling agent. Pass --agents with its name." >&2
    exit 1
  fi
elif [[ "$AGENTS" == "all" ]]; then
  SELECTED=(antigravity claude codex dsh cursor gemini)
else
  IFS=',' read -r -a SELECTED <<< "$AGENTS"
fi

destinations=()
for agent in "${SELECTED[@]}"; do
  case "$agent" in
    antigravity)
      dest="${HOME}/.gemini/config/skills/${NAME}"
      ;;
    claude)
      dest="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/${NAME}"
      ;;
    codex)
      dest="${CODEX_HOME:-$HOME/.codex}/skills/${NAME}"
      ;;
    dsh)
      dest="${HOME}/.dsh/skills/${NAME}"
      ;;
    cursor)
      dest="${HOME}/.cursor/skills/${NAME}"
      ;;
    gemini)
      dest="${HOME}/.gemini/skills/${NAME}"
      ;;
    "")
      continue
      ;;
    *)
      echo "Unknown agent target: $agent" >&2
      exit 1
      ;;
  esac
  destinations+=("$dest")
done
for dest in "${destinations[@]}"; do
  if [[ "$dest" == "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills/$NAME" && $SKILL_ONLY == 0 ]]; then
    root="$(cd "$REPO/../.." && pwd)"
    client="$(command -v claude || command -v claude.cmd || true)"
    if [[ -z "$client" || ! -f "$root/.claude-plugin/marketplace.json" || ! -f "$root/skills/.claude-plugin/plugin.json" ]]; then
      echo "Native Claude installation requires a checkout and Claude Code CLI. Use --skill-only for standalone mode." >&2
      exit 1
    fi
    if command -v cygpath >/dev/null; then root="$(cygpath -m "$root")"; fi
    "$client" plugin marketplace add "$root"
    "$client" plugin install jiudown@jiudown-tools --scope user
    continue
  fi
  if [[ "$dest" == "$HOME/.dsh/skills/$NAME" && $SKILL_ONLY == 0 ]]; then
    root="$(cd "$REPO/../.." && pwd)"
    client="$(command -v dsh || command -v dsh.cmd || true)"
    if [[ -z "$client" || ! -f "$root/dsh/index.mjs" ]]; then
      echo "Native dsh installation requires a checkout and dsh CLI. Use --skill-only for standalone mode." >&2
      exit 1
    fi
    if command -v cygpath >/dev/null; then root="$(cygpath -m "$root")"; fi
    "$client" plugin --profile "$DSH_PROFILE" add "link:$root"
    continue
  fi
  if [[ "$dest" == "${CODEX_HOME:-$HOME/.codex}/skills/$NAME" && $SKILL_ONLY == 0 ]]; then
    root="$(cd "$REPO/../.." && pwd)"
    market="${CODEX_HOME:-$HOME/.codex}/jiudown-marketplace"
    client="${CODEX_APP_RUNTIME_CLI_PATH:-codex}"
    if ! command -v "$client" >/dev/null || [[ ! -f "$root/.agents/plugins/marketplace.json" || ! -f "$root/skills/.codex-plugin/plugin.json" ]]; then
      echo "Codex plugin installation requires a checkout and Codex CLI. Use --skill-only for standalone mode." >&2
      exit 1
    fi
    skill="$market/skills/jiudown"
    mkdir -p "$market/.agents/plugins" "$market/skills/.codex-plugin" "$skill/tools/scrape-worker"
    cp "$root/.agents/plugins/marketplace.json" "$market/.agents/plugins/"
    cp "$root/skills/.codex-plugin/plugin.json" "$market/skills/.codex-plugin/"
    cp -R "$REPO"/{SKILL.md,LICENSES.md,README.md,references,scripts} "$skill/"
    cp "$REPO"/tools/scrape-worker/{static_cli.py,resource_types.py,preview.py,article.py} "$skill/tools/scrape-worker/"
    "$client" plugin marketplace add "$market"
    "$client" plugin add jiudown@jiudown-tools
    template="$REPO/tools/codex-shortcut.md"
    mkdir -p "$(dirname "$dest")"
    if mkdir "$dest" 2>/dev/null; then
      cp "$template" "$dest/SKILL.md"
    elif [[ -e "$dest" || -L "$dest" ]]; then
      if ! cmp -s "$template" "$dest/SKILL.md"; then
        echo "Existing skill left intact. Shortcut skipped: $dest" >&2
      fi
    else
      echo "Cannot create shortcut: $dest" >&2
      exit 1
    fi
    continue
  fi
  if [[ "$dest" == "$HOME/.gemini/config/skills/$NAME" ]]; then
    if [[ -L "$dest" || -e "$dest" ]]; then
      if [[ ! -L "$dest" && -f "$dest/SKILL.md" ]] && cmp -s "$REPO/SKILL.md" "$dest/SKILL.md" && cmp -s "$REPO/scripts/runtime.json" "$dest/scripts/runtime.json"; then
        echo "Already installed: $dest"
        continue
      fi
      echo "Existing skill left intact. Move it aside before upgrading: $dest" >&2
      exit 1
    fi
    mkdir -p "$(dirname "$dest")"
    stage="$(mktemp -d "$(dirname "$dest")/.jiudown-XXXXXXXX")"
    mkdir -p "$stage/tools/scrape-worker"
    cp -R "$REPO"/{LICENSES.md,README.md,references,scripts} "$stage/"
    cp "$REPO"/tools/scrape-worker/{static_cli.py,resource_types.py,preview.py,article.py} "$stage/tools/scrape-worker/"
    cp "$REPO/SKILL.md" "$stage/"
    mv "$stage" "$dest"
    echo "Installed: $dest"
    continue
  fi
  link_skill "$dest" "$REPO"
  echo "$dest -> $REPO"
done
