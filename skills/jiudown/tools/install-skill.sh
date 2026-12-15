#!/usr/bin/env bash
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="jiudown"
CANONICAL="${HOME}/.agents/skills/${NAME}"
FORCE=0
AGENTS="auto"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --force|-f)
      FORCE=1
      shift
      ;;
    --agents|-a)
      AGENTS="${2:-all}"
      shift 2
      ;;
    --help|-h)
      echo "Usage: $0 [--agents all|antigravity,claude,codex,dsh,cursor,gemini] [--force]"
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

link_skill "$CANONICAL" "$REPO"
echo "Canonical skill: $CANONICAL -> $REPO"

if [[ "$AGENTS" == "auto" ]]; then
  SELECTED=()
  [[ -d "${HOME}/.gemini/antigravity" ]] && SELECTED+=(antigravity)
  [[ -d "${HOME}/.claude" ]] && SELECTED+=(claude)
  [[ -d "${HOME}/.codex" ]] && SELECTED+=(codex)
  [[ -d "${HOME}/.dsh" ]] && SELECTED+=(dsh)
  [[ -d "${HOME}/.cursor" ]] && SELECTED+=(cursor)
  [[ -d "${HOME}/.gemini" ]] && SELECTED+=(gemini)
elif [[ "$AGENTS" == "all" ]]; then
  SELECTED=(antigravity claude codex dsh cursor gemini)
else
  IFS=',' read -r -a SELECTED <<< "$AGENTS"
fi

for agent in "${SELECTED[@]}"; do
  case "$agent" in
    antigravity)
      dest="${HOME}/.gemini/antigravity/skills/${NAME}"
      ;;
    claude)
      dest="${HOME}/.claude/skills/${NAME}"
      ;;
    codex)
      dest="${HOME}/.codex/skills/${NAME}"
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
  link_skill "$dest" "$CANONICAL"
  echo "[$agent] $dest -> $CANONICAL"
done
