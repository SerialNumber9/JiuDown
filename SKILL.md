---
name: jiudown-install
description: Install JiuDown for the requesting agent. Use for installation requests only. Web reading and downloads belong to the jiudown skill.
---

# Install JiuDown

Install the [JiuDown skill](skills/jiudown/SKILL.md) through the host-specific route below. The repository root
is an installation guide. Do not copy the whole repository into a skills folder.
Target only the calling agent unless the user explicitly requests others.
If the caller is unknown, ask which agent to install for.

## Choose one route

- For Claude Code, install only the native user plugin. From a checkout use
  `claude plugin marketplace add .` instead of the first line. Restart Claude
  Code or run `/reload-plugins` to use `/jiudown:jiudown`.

  ```sh
  claude plugin marketplace add https://github.com/SerialNumber9/JiuDown.git --sparse .claude-plugin skills
  claude plugin install jiudown@jiudown-tools --scope user
  claude plugin details jiudown
  ```

- For DeepSeek Harness (dsh), install the Cordis plugin in the requesting
  profile. For the desktop app run `dsh plugin --profile desktop add https://codeload.github.com/SerialNumber9/JiuDown/tar.gz/refs/heads/main`.
  Replace `desktop` for a different profile. Keep a local checkout if using
  the linked installer below. Reload that profile and check for `jiudown`.
  Do not also install a standalone skill.
- For Codex, install the native plugin. From GitHub use
  `codex plugin marketplace add https://github.com/SerialNumber9/JiuDown.git` then
  `codex plugin add jiudown@jiudown-tools`. From a checkout use the Windows
  command below or `bash skills/jiudown/tools/install-skill.sh --agents codex`.
  If codex is outside PATH, use the executable in `CODEX_APP_RUNTIME_CLI_PATH`.
  Check `codex plugin list -m jiudown-tools --json` for installed and enabled.
  The checkout installers include the `$jiudown` shortcut. After a direct
  GitHub plugin install, copy [codex-shortcut.md](skills/jiudown/tools/codex-shortcut.md)
  from the repository to `$CODEX_HOME/skills/jiudown/SKILL.md` (default
  `~/.codex/skills/jiudown/SKILL.md`) only if the directory is absent.
  Preserve existing skills. Start a new session. The full name is
  `$jiudown:jiudown`. Do not install a second copy of the runtime.
- For Antigravity App or CLI, copy the skill to the native global directory
  `~/.gemini/config/skills/jiudown/` as real files. From a checkout run
  `powershell -NoProfile -File skills/jiudown/tools/install-skill.ps1 -Agents antigravity`
  or `bash skills/jiudown/tools/install-skill.sh --agents antigravity`.
  Check **Plugins → Installed → Skills & Rules** for `/jiudown`.
  Reload the Antigravity window if the list is stale (Ctrl+R on Windows).
- For other agents installing from GitHub, use the agent's private skill installer with
  [the exact skill path](https://github.com/SerialNumber9/JiuDown/tree/main/skills/jiudown).
  Skip the checkout commands after installation.
- From a Windows x64 checkout, run the one matching command at the repository root.
  Codex uses `powershell -NoProfile -File skills/jiudown/tools/install-skill-fast.ps1 -Agents codex`.
  dsh uses `powershell -NoProfile -File skills/jiudown/tools/install-skill-fast.ps1 -Agents dsh`.
- For other supported Windows agents use `powershell -NoProfile -File skills/jiudown/tools/install-skill.ps1 -Agents NAME`.
  On Unix use `bash skills/jiudown/tools/install-skill.sh --agents NAME`.
  Replace NAME with the caller. Keep the checkout for linked installs.

## Verify once

From the installed skill directory run `powershell -NoProfile -File scripts/jiudown.ps1 doctor`
on Windows or `bash scripts/jiudown.sh doctor` on Unix. Check both `ok` and
`data.ok`. Report the runtime mode. In `native-lazy` mode missing workers
install on demand. Skip prefetching unless requested. The `python-static`
fallback supports only static operations. See [runtime details](skills/jiudown/README.md).
