#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [[ -n "${JIUDOWN_SKILL_CLI:-}" ]]; then
  exec "$JIUDOWN_SKILL_CLI" "$@"
elif [[ -x "$ROOT/target/release/jiudown-skill.exe" ]]; then
  exec "$ROOT/target/release/jiudown-skill.exe" "$@"
elif [[ -x "$ROOT/target/release/jiudown-skill" ]]; then
  exec "$ROOT/target/release/jiudown-skill" "$@"
elif [[ -x "$ROOT/jiudown-skill.exe" ]]; then
  exec "$ROOT/jiudown-skill.exe" "$@"
fi
echo '{"ok":false,"error":{"code":"runtime_missing","message":"jiudown-skill CLI not found"}}' >&2
exit 127
