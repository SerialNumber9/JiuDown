"""Exercise installer targeting with a fake runtime and isolated agent homes."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SKILL = Path(__file__).resolve().parents[1] / "skills/jiudown"
BASH = shutil.which("bash") or os.environ.get("BASH_EXE")


class InstallScope(unittest.TestCase):
    def check_scope(self, script, markers, expected, explicit=None):
        with tempfile.TemporaryDirectory(prefix="scope ") as tmp:
            home = Path(tmp)
            repo = home / "source"
            shutil.copytree(SKILL / "tools", repo / "tools",
                            ignore=shutil.ignore_patterns("bt-worker", "__pycache__"))
            for name in ("scripts", "references", "tools/scrape-worker"):
                (repo / name).mkdir(exist_ok=True)
            for name in ("SKILL.md", "LICENSES.md", "README.md", "scripts/runtime.json"):
                (repo / name).touch()
            (repo / "scripts/runtime.ps1").write_text("throw 'unexpected download'" if not expected or expected == ["antigravity"] else "'mock'")
            for name in (".codex", ".dsh", ".claude", ".gemini", ".cursor", ".agents"):
                (home / name).mkdir()
            env = {k: v for k, v in os.environ.items() if not k.upper().startswith(
                ("CODEX_", "DSH_", "CLAUDE", "CURSOR_", "GEMINI_", "ANTIGRAVITY_"))}
            env.update(HOME=str(home), USERPROFILE=str(home), LOCALAPPDATA=str(home / "local"))
            env.update({marker: "test" for marker in markers})
            shell = script.endswith(".sh")
            cmd = [BASH] if shell else ["powershell.exe", "-NoProfile", "-File"]
            cmd.append(str(repo / "tools" / script))
            if "claude" in expected or "codex" in expected or "dsh" in expected:
                cmd.append("--skill-only" if shell else "-SkillOnly")
            if explicit:
                cmd.extend(["--agents" if shell else "-Agents", explicit])
            result = subprocess.run(cmd, env=env, cwd=home, capture_output=True, timeout=20)
            self.assertEqual(result.returncode == 0, bool(expected), result.stderr)
            found = {path.parent.parent.name for path in home.glob(".*/skills/jiudown")}
            native = home / ".gemini/config/skills/jiudown"
            self.assertEqual(native.exists(), "antigravity" in expected)
            self.assertFalse((home / ".gemini/antigravity/skills/jiudown").exists())
            if native.exists():
                self.assertEqual(native.resolve(), native.absolute())
                self.assertTrue((native / "SKILL.md").is_file())
                self.assertTrue((native / "scripts/runtime.json").is_file())
                self.assertTrue((native / "tools/scrape-worker/static_cli.py").is_file())
                self.assertTrue((native / "tools/scrape-worker/article.py").is_file())
                subprocess.run(cmd, env=env, cwd=home, capture_output=True, timeout=20, check=True)
                found.add(".antigravity")
            self.assertEqual(found, {"." + agent for agent in expected})
            self.assertFalse((home / ".agents/skills").exists())

    @unittest.skipUnless(os.environ.get("CODEX_APP_RUNTIME_CLI_PATH") or shutil.which("codex"),
                         "Codex CLI required")
    def test_native_codex(self):
        client = os.environ.get("CODEX_APP_RUNTIME_CLI_PATH") or shutil.which("codex")
        commands = []
        if os.name == "nt":
            commands.append(["powershell.exe", "-NoProfile", "-File",
                             SKILL / "tools/install-skill.ps1", "-Agents", "codex"])
        if BASH:
            commands.append([BASH, SKILL / "tools/install-skill.sh", "--agents", "codex"])
        for command in commands:
            with self.subTest(command=command), tempfile.TemporaryDirectory(prefix="plugin ") as tmp:
                home = Path(tmp)
                config = home / ".codex"
                config.mkdir()
                env = dict(os.environ, USERPROFILE=tmp, HOME=tmp, CODEX_HOME=str(config),
                           CODEX_APP_RUNTIME_CLI_PATH=client, LOCALAPPDATA=str(home / "local"))
                def execute(cmd):
                    proc = subprocess.run(cmd, cwd=tmp, env=env, capture_output=True, timeout=40)
                    self.assertEqual(proc.returncode, 0, proc.stderr)
                    return proc.stdout
                execute(command)
                execute(command)
                result = json.loads(execute([client, "plugin", "list", "-m", "jiudown-tools", "--json"]))
                plugin, = result["installed"]
                self.assertEqual(plugin["pluginId"], "jiudown@jiudown-tools")
                self.assertTrue(plugin["installed"] and plugin["enabled"])
                root = Path(plugin["source"]["path"])
                manifest = json.loads((root / ".codex-plugin/plugin.json").read_bytes())
                self.assertEqual(manifest["interface"]["displayName"], "JiuDown")
                skill = root / manifest["skills"]
                self.assertTrue((skill / "SKILL.md").is_file())
                self.assertTrue((skill / "scripts/runtime.json").is_file())
                self.assertTrue((skill / "tools/scrape-worker/preview.py").is_file())
                self.assertTrue((skill / "tools/scrape-worker/article.py").is_file())
                self.assertFalse((skill / "target").exists())
                shortcut = config / "skills/jiudown/SKILL.md"
                self.assertEqual(shortcut.read_bytes(), (SKILL / "tools/codex-shortcut.md").read_bytes())
                self.assertIn("jiudown:jiudown", shortcut.read_text())
                self.assertEqual(list(shortcut.parent.iterdir()), [shortcut])
                shortcut.write_text("existing user skill")
                execute(command)
                self.assertEqual(shortcut.read_text(), "existing user skill")
                self.assertFalse((home / ".dsh").exists())

    def matrix(self, script):
        for markers, expected, explicit in (
            (["CODEX_THREAD_ID"], ["codex"], None),
            (["CLAUDECODE"], ["claude"], None),
            (["DSH_SESSION_ID"], ["dsh"], None),
            (["ANTIGRAVITY_SESSION_ID"], ["antigravity"], None),
            (["CODEX_THREAD_ID"], ["antigravity"], "antigravity"),
            ([], [], None),
            (["DSH_SESSION_ID", "CODEX_THREAD_ID"], [], None),
            (["CODEX_THREAD_ID"], ["dsh"], "dsh"),
            ([], ["codex", "dsh"], "codex,dsh"),
        ):
            with self.subTest(script=script, markers=markers, explicit=explicit):
                self.check_scope(script, markers, expected, explicit)

    @unittest.skipUnless(os.name == "nt", "Windows PowerShell")
    def test_powershell(self):
        self.matrix("install-skill-fast.ps1")
        self.matrix("install-skill.ps1")

    @unittest.skipUnless(BASH, "Bash")
    def test_bash(self):
        self.matrix("install-skill.sh")


if __name__ == "__main__":
    unittest.main()
