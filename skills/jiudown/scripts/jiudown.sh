#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "$ROOT/../.." 2>/dev/null && pwd || true)"
if [[ ( "${1:-}" == read || "${1:-}" == fetch ) && " $* " == *" --dynamic "* && "${JIUDOWN_NATIVE_CAPTURE:-}" != 1 ]] && (command -v python3 >/dev/null || command -v python >/dev/null); then
  exec "$(command -v python3 || command -v python)" "$ROOT/tools/scrape-worker/static_cli.py" "$@"
elif [[ "${1:-}" == read && ( " $* " == *" --preview "* || " $* " == *" --article "* ) ]]; then
  if command -v python3 >/dev/null; then
    exec python3 "$ROOT/tools/scrape-worker/static_cli.py" "$@"
  fi
  exec python "$ROOT/tools/scrape-worker/static_cli.py" "$@"
elif [[ -n "${JIUDOWN_SKILL_CLI:-}" ]]; then
  exec "$JIUDOWN_SKILL_CLI" "$@"
elif [[ "${OS:-}" == Windows_NT ]] && command -v powershell.exe >/dev/null 2>&1; then
  exec powershell.exe -NoProfile -File "$ROOT/scripts/jiudown.ps1" "$@"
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
elif command -v python3 >/dev/null 2>&1; then
  exec python3 "$ROOT/tools/scrape-worker/static_cli.py" "$@"
elif command -v python >/dev/null 2>&1; then
  exec python "$ROOT/tools/scrape-worker/static_cli.py" "$@"
fi
echo '{"ok":false,"error":{"code":"runtime_missing","message":"Install Python 3.9+ or provide JIUDOWN_SKILL_CLI"}}' >&2
exit 127
