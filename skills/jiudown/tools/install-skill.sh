#!/usr/bin/env bash
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME=jiudown
TARGET="${HOME}/.agents/skills/${NAME}"
LINK="${HOME}/.claude/skills/${NAME}"
FORCE=0
[[ "${1:-}" == "--force" ]] && FORCE=1

for path in "$LINK" "$TARGET"; do
  if [[ -L "$path" || -d "$path" || -e "$path" ]]; then
    if [[ -L "$path" ]]; then
      rm "$path"
    elif [[ $FORCE -eq 1 ]]; then
      rm -rf "$path"
    else
      echo "$path already exists; pass --force to replace it" >&2
      exit 1
    fi
  fi
done
mkdir -p "$(dirname "$TARGET")" "$(dirname "$LINK")"
ln -s "$REPO" "$TARGET"
ln -s "$TARGET" "$LINK"
echo "Skill: $TARGET -> $REPO"
echo "Claude discovery: $LINK -> $TARGET"
