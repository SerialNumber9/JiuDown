# Resolve session identity, never infer the caller from installed directories.
function Get-JiuDownCaller {
    $callers = @(
        if ($env:CODEX_THREAD_ID -or $env:CODEX_SESSION_ID) { 'codex' }
        if ($env:DSH_SESSION_ID -or $env:DSH_THREAD_ID) { 'dsh' }
        if ($env:CLAUDECODE -or $env:CLAUDE_CODE_SESSION_ID) { 'claude' }
        if ($env:CURSOR_AGENT -or $env:CURSOR_TRACE_ID) { 'cursor' }
        if ($env:GEMINI_CLI -or $env:GEMINI_SESSION_ID) { 'gemini' }
        if ($env:ANTIGRAVITY_SESSION_ID) { 'antigravity' }
    )
    if ($callers.Count -ne 1) {
        throw 'Cannot identify a single calling agent. Pass -Agents with its name, e.g. -Agents dsh.'
    }
    return $callers[0]
}
