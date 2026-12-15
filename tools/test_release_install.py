"""Exercise the Windows release ZIP as a new Codex user, without personal credentials."""
import argparse
import functools
import hashlib
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import zipfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    parser.add_argument("--assets", type=Path, help="Local runtime packages for pre-release testing")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="JiuDown 验收 ", dir=args.archive.resolve().parent.parent) as tmp:
        home = Path(tmp)
        codex = home / ".codex"
        codex.mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith("JIUDOWN_")}
        env.update(HOME=tmp, USERPROFILE=tmp, CODEX_HOME=str(codex),
                   APPDATA=str(home / "roaming"), LOCALAPPDATA=str(home / "local"),
                   NO_PROXY="localhost,127.0.0.1")
        if args.assets:
            env["JIUDOWN_ASSETS"] = str(args.assets.resolve())
        with zipfile.ZipFile(args.archive) as z:
            z.extractall(home / "bundle")
        source = home / "bundle/skills/jiudown"
        version = json.loads((home / "bundle/package.json").read_text("utf8"))["version"]
        ps = ["powershell.exe", "-NoProfile", "-File"]
        subprocess.run(ps + [source / "tools/install-skill-fast.ps1", "-Agents", "codex"],
                       cwd=home, env=env, check=True, timeout=90)
        skill = codex / "plugins/cache/jiudown-tools/jiudown" / version / "jiudown"
        assert (skill / "SKILL.md").is_file()
        assert (codex / "skills/jiudown/SKILL.md").is_file()
        assert not any((home / d).exists() for d in (".claude", ".gemini", ".dsh"))

        def cli(*argv):
            r = subprocess.run(ps + [skill / "scripts/jiudown.ps1", *argv], cwd=skill,
                               env=env, stdout=subprocess.PIPE, timeout=240, check=True)
            response = json.loads(r.stdout)
            assert response["ok"], response
            print(argv[0], "OK", flush=True)
            return response["data"]

        assert cli("doctor")["ok"]
        assert cli("x-auth")["storage"] == "dpapi"
        for component in ("bt", "scrape", "media"):
            subprocess.run(ps + [skill / "scripts/runtime.ps1", component], cwd=skill,
                           env=env, timeout=600, check=True)
        root = home / "site"
        root.mkdir()
        (root / "index.html").write_text('<title>Test</title><p>Read this public test paragraph.</p>'
            '<div id="media"></div><script>setTimeout(()=>document.querySelector("#media").innerHTML='
            """'<video src="/clip.mp4"></video>',2200)</script>""", "utf8")
        ff = shutil.which("ffmpeg")
        assert ff, "Release test requires ffmpeg"
        def media(*argv):
            subprocess.run([ff, "-v", "error", "-xerror", *argv], cwd=root, check=True, timeout=40)
        media("-f", "lavfi", "-i", "testsrc2=size=320x180:rate=15", "-t", "3", "-c:v", "libx264", "clip.mp4")
        media("-i", "clip.mp4", "-c", "copy", "-f", "hls", "-hls_time", "1", "play.m3u8")
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(root))
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            url = f"http://127.0.0.1:{server.server_port}/"
            try:
                assert cli("read", url, "--preview")["title"] == "Test"
                assert "public test" in cli("read", url, "--article")["pages"][0]["text"]
                result = cli("read", url, "--dynamic")
                assert result["dynamic"] and any(x["url"] == url+"clip.mp4" for x in result["resources"])
                dest = home / "verified.mp4"
                cli("download", url+"clip.mp4", "--out", dest)
                assert hashlib.sha256(dest.read_bytes()).digest() == hashlib.sha256((root/"clip.mp4").read_bytes()).digest()
                for name in ("clip.mp4", "play.m3u8"):
                    result = cli("download", url+name)
                    file = Path(result["output"])
                    assert file.is_file() and file.resolve().is_relative_to(home) and ")s." not in file.name
                    media("-i", str(file), "-f", "null", "-")
            finally:
                server.shutdown()
    print("Release installation and media tests passed")


if __name__ == "__main__":
    main()
