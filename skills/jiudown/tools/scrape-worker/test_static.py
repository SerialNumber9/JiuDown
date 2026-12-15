"""Offline regression tests for a clean Codex installation."""
import gzip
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
        if self.path.startswith("/article"):
            self.end_headers()
            self.wfile.write(('<html class="feature-menu-disabled"><title>Demo</title>'
                              '<nav>navigation links should never appear on screen</nav>'
                              '<p>Plain text about something that is unrelated.</p>'
                              '<p>这是有关光合作用原理的简短文字说明，介绍能量转换。</p>'
                              '<p>Read <a class="reference internal">the linked term</a> in this paragraph now.</p>'
                              '</html>').encode())
            return
        if self.path == "/gzip":
            self.send_header("Content-Encoding", "gzip")
            self.end_headers()
            self.wfile.write(gzip.compress(b'<title>First</title><title>First</title>'
                                          b'<meta property="og:image" content="/poster.jpg">'))
            return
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

    def test_unicode_url(self):
        data = self.cli("read", self.url + "长江?q=市+%20&v=1")
        self.assertEqual(data["url"], self.url + "%E9%95%BF%E6%B1%9F?q=%E5%B8%82+%20&v=1")
        self.cli("read", "https://user@example.org/上海市", ok=False)

    def test_doctor(self):
        self.assertEqual(self.cli("doctor")["runtime"], "python-static")

    def test_read(self):
        data = self.cli("read", self.url)
        self.assertEqual(data["title"], "Test & Demo")
        self.assertEqual([r["url"] for r in data["resources"]],
                         [self.url + "files/a.png", self.url + "files/b.pdf"])

    def test_preview(self):
        data = self.cli("read", self.url + "gzip", "--preview")
        self.assertEqual(data["title"], "First")
        self.assertEqual(data["image"], self.url + "poster.jpg")
        self.assertNotIn("resources", data)
        self.assertIsNone(self.cli("read", self.url, "--preview")["image"])

    def test_site_metadata(self):
        for url, image in [
            ("https://www.bilibili.com/video/BV123", "//i0.hdslb.com/bfs/archive/transparent.png@1280w"),
            ("https://www.pixiv.net/artworks/123", "https://s.pximg.net/www/images/pixiv_logo2025.png"),
            ("https://example.org", "javascript:alert(1)"),
        ]:
            page = Page(url)
            page.feed(f'<meta property="og:image" content="{image}"><img src="unrelated.jpg">')
            self.assertIsNone(page.get_preview()[1])
        page = Page("https://www.pixiv.net/en/artworks/123")
        page.feed('<title>Localized</title><meta name="twitter:title" content="Original">')
        self.assertEqual(page.get_preview()[0], "Original")

    def test_watch_metadata(self):
        video = "abcdefghijk"
        url = "https://www.youtube.com/watch?v=" + video
        image = "https://i.ytimg.com/vi/" + video + "/hqdefault.jpg"
        overlay = {"playerOverlayVideoDetailsRenderer": {"title": {"simpleText": "Video"}}}
        data = {"currentVideoEndpoint": {"watchEndpoint": {"videoId": video}},
                "playerOverlays": {"playerOverlayRenderer": {"videoDetails": overlay}}}
        for markup in [f'<link as="image" href="{image}">', f'<div style="background:url({image})"></div>']:
            page = Page(url)
            page.feed('<title>- YouTube</title><script>var ytInitialData = {bad}</script>'
                      '<link as="image" href="https://i.ytimg.com/vi/other/poster.jpg">'
                      '<script>var ytInitialData = ' + json.dumps(data) + ';</script>' + markup)
            self.assertEqual(page.get_preview(), ("Video", image))
        other = Page(url.replace(video, "12345678901"))
        other.feed('<script>var ytInitialData = ' + json.dumps(data) + ';</script>' + markup)
        self.assertEqual(other.get_preview(), ("", None))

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

    def test_article(self):
        data = self.cli("read", self.url+"article", self.url+"article2", "--article")
        first, second = data["pages"]
        self.assertEqual(first["title"], "Demo")
        self.assertIn("the linked term", first["text"])
        self.assertNotIn("navigation", first["text"])
        self.assertFalse(second["text"])

    def test_article_budget(self):
        args = ("read", self.url+"article", "--article", "--query", "光合作用", "--budget", "64")
        short = self.cli(*args)["pages"][0]
        self.assertTrue(short["truncated"])
        self.assertIn("光合作用", short["text"])
        self.assertLessEqual(len(short["text"].encode()), 64)
        self.assertGreater(len(self.cli(*args, "--more")["pages"][0]["text"]), len(short["text"]))

    def test_article_partial(self):
        pages = self.cli("read", "file:///bad", self.url+"article", "--article")["pages"]
        self.assertIn("error", pages[0])
        self.assertTrue(pages[1]["text"])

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
