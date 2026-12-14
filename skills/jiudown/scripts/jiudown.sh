#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$ROOT/../.." 2>/dev/null && pwd || true)"
if [[ -n "${JIUDOWN_SKILL_CLI:-}" ]]; then
  exec "$JIUDOWN_SKILL_CLI" "$@"
elif [[ -n "$REPO_ROOT" && -x "$REPO_ROOT/target/release/jiudown-cli" ]]; then
  exec "$REPO_ROOT/target/release/jiudown-cli" "$@"
elif [[ -x "$ROOT/jiudown-cli" ]]; then
  exec "$ROOT/jiudown-cli" "$@"
elif command -v jiudown-cli >/dev/null 2>&1; then
  exec jiudown-cli "$@"
elif [[ -x "$ROOT/target/release/jiudown-skill" ]]; then
  exec "$ROOT/target/release/jiudown-skill" "$@"
elif [[ -x "$ROOT/target/release/jiudown-skill.exe" ]]; then
  exec "$ROOT/target/release/jiudown-skill.exe" "$@"
elif [[ -x "$ROOT/jiudown-skill" ]]; then
  exec "$ROOT/jiudown-skill" "$@"
elif [[ -x "$ROOT/jiudown-skill.exe" ]]; then
  exec "$ROOT/jiudown-skill.exe" "$@"
fi
echo '{"ok":false,"error":{"code":"runtime_missing","message":"jiudown-cli / jiudown-skill CLI not found"}}' >&2
exit 127
