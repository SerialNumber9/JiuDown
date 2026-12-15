# JiuDown agent instructions

For an installation request, default to the agent skill unless the user asks
for the desktop application. Follow [the installation guide](SKILL.md).
Use the native plugin marketplace for Codex and Claude Code, and the Cordis bundle for dsh.
For other agents install only
`skills/jiudown` for the requesting agent. Never infer targets
from existing directories. Multiple targets require an explicit request.

For page reading or downloads, go directly to the
[operational skill](skills/jiudown/SKILL.md). If already installed, use its
wrapper without reinstalling. Keep runtime instructions in that file.

Routine installation needs no repository scan, source build, desktop setup
or component search. These shortcuts apply only to installation requests.
