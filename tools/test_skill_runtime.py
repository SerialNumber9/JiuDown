"""End-to-end Windows test. Pass a directory containing the six pinned assets."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SKILL = Path(__file__).resolve().parents[1] / "skills/jiudown"
MANIFEST = json.loads((SKILL / "scripts/runtime.json").read_text())


class Page(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html" if self.path == "/" else "application/pdf")
        self.end_headers()
        self.wfile.write(b'<title>Demo</title><a href="/file.pdf">Test</a>' if self.path == "/"
                         else b"%PDF-1.4 demo")


def check(home, assets, url):
    env = {k: v for k, v in os.environ.items() if not k.startswith("JIUDOWN_")}
    env.pop("PSModulePath", None)
    env.update(USERPROFILE=str(home), CODEX_HOME=str(home / ".codex"),
               LOCALAPPDATA=str(home / "local"), JIUDOWN_ASSETS=str(assets))
    cache = home / "local/JiuDown/skill" / MANIFEST["tag"]
    codex = home / ".codex/skills/jiudown/scripts/jiudown.ps1"
    dsh = home / ".dsh/skills/jiudown/scripts/jiudown.ps1"

    def run(script, *args, success=True):
        proc = subprocess.run(["powershell.exe", "-NoProfile", "-File", script, *args],
                              capture_output=True, timeout=100, env=env, cwd=home)
        assert (proc.returncode == 0) == success, (proc.stdout, proc.stderr)
        if success and script in (codex, dsh):
            result = json.loads(proc.stdout)
            assert result["ok"], result
            return result["data"]

    installer = SKILL / "tools/install-skill-fast.ps1"
    run(installer, "-Agents", "codex,dsh", "-SkillOnly")
    run(installer, "-Agents", "codex,dsh", "-SkillOnly")
    assert not list((cache / "bin").iterdir())
    assert run(codex, "doctor")["runtime"] == "native-lazy"
    page = run(dsh, "read", url)
    assert page["title"] == "Demo"
    download = home / "downloads"
    download.mkdir()
    run(codex, "config", "set", "download_dir", download)
    assert Path(run(dsh, "config", "get")["download_dir"]) == download
    plan = home / "plan.json"
    plan.write_text(json.dumps(page), encoding="utf8")
    run(dsh, "download", "--resources", plan)
    assert any(p.read_bytes() == b"%PDF-1.4 demo" for p in download.rglob("*") if p.is_file())
    assert set(p.name for p in (cache / "bin").glob("*.exe")) == {"jiudown-scrape.exe"}
    torrent = home / "sample.torrent"
    torrent.write_bytes(b"d4:infod6:lengthi1e4:name4:test12:piece lengthi16384e6:pieces20:"
                        + b"x" * 20 + b"ee")
    run(codex, "probe", url + "sample.torrent", "--torrent-file", torrent)
    assert (cache / "bin/jiudown-bt.exe").exists()
    assert not (cache / "bin/ffmpeg.exe").exists()
    assert "pixiv" in run(dsh, "project", "help")["commands"]
    assert not (cache / "bin/ffmpeg.exe").exists()
    run(dsh, "install-runtime", "--yes")
    assert run(codex, "doctor")["fully_installed"]
    for exe in ("yt-dlp", "ffmpeg", "ffprobe"):
        subprocess.run([cache / "bin" / (exe + ".exe"),
                        "--version" if exe == "yt-dlp" else "-version"],
                       check=True, timeout=30, stdout=subprocess.DEVNULL)
    bad = home / "invalid"
    bad.mkdir()
    env["JIUDOWN_ASSETS"] = str(bad)
    assert run(codex, "install-runtime", "--yes")["fully_installed"]
    notice = cache / "bin/anacrolix-torrent-SOURCE.txt"
    notice.write_bytes(b"broken")
    (bad / "jiudown-bt-windows-x64.zip").write_bytes(b"invalid")
    run(dsh, "install-runtime", "--yes", success=False)
    env["JIUDOWN_ASSETS"] = str(assets)
    assert run(codex, "install-runtime", "--yes")["fully_installed"]
    assert notice.read_bytes() != b"broken"
    env["JIUDOWN_STATIC"] = "1"
    assert run(dsh, "doctor")["runtime"] == "python-static"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="JiuDown test ") as tmp:
        with ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                check(Path(tmp), Path(sys.argv[1]).resolve(), f"http://127.0.0.1:{server.server_port}/")
            finally:
                server.shutdown()
    print("Shared runtime tests passed")
