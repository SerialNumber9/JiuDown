---
name: jiudown
description: Explicit $jiudown shortcut for the JiuDown Codex plugin. Use only when the user invokes this short name.
---

Use the enabled `jiudown:jiudown` plugin skill for the original request, preserving all arguments.
Read its SKILL.md at the path in the current session's available skills and resolve its scripts relative to that file.
If the plugin skill is unavailable, stop and ask the user to enable JiuDown and start a new session.
Do not call this shortcut recursively or use a stale plugin cache.
