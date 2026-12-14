"""Exercise cold launch and on-demand tool extraction from the actual portable EXE."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import psutil


PDF = b"%PDF-1.4\nfixture\n"
TORRENT = (b"d4:infod6:lengthi4e4:name4:test12:piece lengthi4e6:pieces20:"
           + hashlib.sha1(b"data").digest() + b"ee")


class Fixture(BaseHTTPRequestHandler):
    def reply(self):
        if self.path == "/report.pdf":
            mime, body = "application/pdf", PDF
        elif self.path == "/clip.webm":
            mime, body = "video/webm", b"fixture"
        elif self.path == "/page":
            mime, body = "text/html", b'<a href="/report.pdf">PDF</a>'
        else:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(body)

    do_GET = do_HEAD = reply

    def log_message(self, *_):
        pass


def cold_launch(root, launcher):
    startup = subprocess.STARTUPINFO()
    startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
    subprocess.run([str(launcher)], cwd=root, startupinfo=startup, check=True, timeout=25)
    target = root / "data/app/JiuDown.exe"
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        for process in psutil.process_iter(["exe"]):
            if (process.info["exe"] and Path(process.info["exe"]) == target
                    and (root / "logs/app.log").is_file()):
                process.terminate()
                process.wait(timeout=10)
                return
        time.sleep(0.05)
    raise AssertionError("portable wrapper did not launch the packaged app")


def assert_extracted(root, manifest, expected):
    cache = root / "data/runtime"
    groups = {path.name for path in cache.iterdir() if path.is_dir()} if cache.is_dir() else set()
    assert groups == {f"{group}-{manifest[group]['key']}" for group in expected}, groups
    for group in expected:
        directory = cache / f"{group}-{manifest[group]['key']}"
        assert {file.name for file in directory.iterdir()} == {entry["name"] for entry in manifest[group]["files"]}
        for entry in manifest[group]["files"]:
            with (directory / entry["name"]).open("rb") as file:
                assert hashlib.file_digest(file, "sha256").hexdigest() == entry["sha256"]


def verify(root, portable, test_exe, url, include_scrapling):
    launcher = root / "便携测试.exe"
    shutil.copyfile(portable, launcher)
    (root / "Download").mkdir()
    (root / "Download/keep.txt").write_bytes(b"existing download")
    (root / "bin").mkdir()
    (root / "bin/keep.txt").write_bytes(b"existing custom file")
    cold_launch(root, launcher)
    app = root / "data/app"
    assert (app / "launcher.txt").read_text(encoding="utf-8") == launcher.name
    assert not (root / "data/runtime").exists()
    assert {file.name for file in (root / "bin").iterdir()} == {"keep.txt"}
    manifest = json.loads((app / "runtime.json").read_text(encoding="utf-8"))
    assert ("scrape" in manifest) == include_scrapling
    suite = app / "runtime-fixture.exe"
    shutil.copyfile(test_exe, suite)

    def run(phase, endpoint=""):
        env = dict(os.environ, JIUDOWN_RUNTIME_PHASE=phase, JIUDOWN_RUNTIME_URL=url + endpoint)
        env.pop("JIUDOWN_RUNTIME_SCRAPE", None)
        if include_scrapling:
            env["JIUDOWN_RUNTIME_SCRAPE"] = "1"
        result = subprocess.run(
            [str(suite), "--exact", "runtime::tests::portable_runtime_fixture", "--ignored", "--nocapture"],
            env=env, cwd=root, capture_output=True, timeout=70, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        assert result.returncode == 0, (phase, (result.stdout + result.stderr).decode(errors="replace"))

    run("file", "/report.pdf")
    assert_extracted(root, manifest, set())
    (root / "fixture.torrent").write_bytes(TORRENT)
    run("torrent")
    assert_extracted(root, manifest, {"torrent"})
    run("extractor", "/clip.webm")
    assert_extracted(root, manifest, {"torrent", "extractor"})

    renamed = root / "移动后启动.exe"
    launcher.rename(renamed)
    cold_launch(root, renamed)
    assert (app / "launcher.txt").read_text(encoding="utf-8") == renamed.name
    with ThreadPoolExecutor(max_workers=2) as pool:
        for future in [pool.submit(run, "ffmpeg") for _ in range(2)]:
            future.result()
    groups = {"torrent", "extractor", "ffmpeg"}
    assert_extracted(root, manifest, groups)
    (root / f"data/runtime/ffmpeg-{manifest['ffmpeg']['key']}/ffprobe.exe").unlink()
    run("ffmpeg")
    assert_extracted(root, manifest, groups)
    if include_scrapling:
        run("scrape", "/page")
        assert_extracted(root, manifest, groups | {"scrape"})
    assert (root / "Download/keep.txt").read_bytes() == b"existing download"
    assert (root / "bin/keep.txt").read_bytes() == b"existing custom file"


def verify_upgrade(root, portable, baseline):
    launcher = root / "便携更新.exe"
    shutil.copyfile(baseline, launcher)
    cold_launch(root, launcher)
    version_file = root / "data/version.txt"
    previous = version_file.read_bytes()
    tool = root / "bin/yt-dlp.exe"
    old_tool = tool.stat()
    marker = root / "data/home_messages.json"
    marker.write_text('["my message"]', encoding="utf-8")
    shutil.copyfile(portable, launcher)
    cold_launch(root, launcher)
    assert version_file.read_bytes() != previous
    assert tool.stat().st_mtime_ns == old_tool.st_mtime_ns
    assert tool.stat().st_size == old_tool.st_size
    assert marker.read_text(encoding="utf-8") == '["my message"]'
    assert (root / "data/app/runtime.json").is_file()
    assert not (root / "data/runtime").exists()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--portable", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--include-scrapling", action="store_true")
    parser.add_argument("--baseline", type=Path, help="old eager-extraction portable EXE for upgrade check")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="jiudown-runtime-") as temporary:
        root = Path(temporary)
        sandbox = root / "clean"
        sandbox.mkdir()
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                verify(sandbox, args.portable.resolve(), args.test_exe.resolve(),
                       f"http://127.0.0.1:{server.server_port}", args.include_scrapling)
            finally:
                server.shutdown()
                thread.join()
        if args.baseline:
            upgrade = root / "upgrade"
            upgrade.mkdir()
            verify_upgrade(upgrade, args.portable.resolve(), args.baseline.resolve())
    print("Portable on-demand component integration verified")


if __name__ == "__main__":
    main()
