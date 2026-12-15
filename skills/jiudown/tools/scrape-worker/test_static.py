"""Offline regression tests for a clean Codex installation."""
import json
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from static_cli import Page

CLI = Path(__file__).with_name("static_cli.py")
HTML = b"""<title>Test &amp; Demo</title><base href="/files/">
<img src="a.png#x"><img src="a.png"><a href="b.pdf">doc</a>
<img src="file:///x"><img src="https://user@example.com/x">"""


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(HTML if self.path == "/" else b"test")

    def log_message(self, *args):
        pass


class StaticTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
        cls.url = f"http://127.0.0.1:{server.server_port}/"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cls.addClassCleanup(server.server_close)
        cls.addClassCleanup(server.shutdown)

    def cli(self, *args, ok=True):
        proc = subprocess.run([sys.executable, "-S", CLI, *args], capture_output=True, timeout=10)
        result = json.loads(proc.stdout)
        self.assertEqual(proc.returncode, 0 if ok else 1, result)
        self.assertEqual(result["ok"], ok)
        return result.get("data")

    def test_doctor(self):
        self.assertEqual(self.cli("doctor")["runtime"], "python-static")

    def test_read(self):
        data = self.cli("read", self.url)
        self.assertEqual(data["title"], "Test & Demo")
        self.assertEqual([r["url"] for r in data["resources"]],
                         [self.url + "files/a.png", self.url + "files/b.pdf"])

    def test_save(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "new file"
            self.cli("fetch", self.url, "--out", path)
            self.assertEqual(path.read_bytes(), HTML)
            self.cli("download", self.url + "a", "--out", path, ok=False)
            self.assertEqual(path.read_bytes(), HTML)
            path.unlink()
            self.cli("download", self.url + "a", "--out", path)
            self.assertEqual(path.read_bytes(), b"test")

    def test_reject(self):
        self.cli("read", self.url, "--dynamic", ok=False)
        self.cli("read", "file:///etc/hosts", ok=False)
        self.cli("probe", self.url, ok=False)

    def test_limit(self):
        page = Page(self.url)
        page.feed("".join(f'<img src="{i}">' for i in range(501)))
        self.assertEqual(len(page.resources), 500)


if __name__ == "__main__":
    unittest.main()
