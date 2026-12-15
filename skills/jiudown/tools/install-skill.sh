#!/usr/bin/env bash
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="jiudown"
FORCE=0
AGENTS="auto"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --force|-f)
      FORCE=1
      shift
      ;;
    --agents|-a)
      AGENTS="${2:?--agents requires a target}"
      shift 2
      ;;
    --help|-h)
      echo "Usage: $0 [--agents auto|all|antigravity,claude,codex,dsh,cursor,gemini] [--force]"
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
      dest="${HOME}/.gemini/antigravity/skills/${NAME}"
      ;;
    claude)
      dest="${HOME}/.claude/skills/${NAME}"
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
  link_skill "$dest" "$REPO"
  echo "$dest -> $REPO"
done
