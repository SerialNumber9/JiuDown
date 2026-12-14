import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in {"/demo/one.txt", "/demo/two.txt"}:
            expected = f"http://127.0.0.1:{self.server.server_port}/demo"
            if self.headers.get("Referer") != expected:
                self.send_response(403)
                self.end_headers()
                return
            body = ("JiuDown Scrapling integration: " + self.path).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if self.path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/page")
            self.end_headers()
            return
        if self.path == "/media-data.pdf?token=frame":
            self.send_response(200)
            self.send_header("Content-Type", "video/webm")
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"test")
            return
        if self.path == "/attachment":
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Disposition", 'attachment; filename="export.json"')
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"{}")
            return
        if self.path == "/opaque?token=one%2Btwo":
            body = b"#EXTM3U\n"
            self.send_response(200)
            self.send_header("Content-Type", "application/vnd.apple.mpegurl")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        charset = "utf-8"
        if self.path == "/demo":
            body = '<title>网页抓取测试</title><a href="/demo/one.txt">第一个文件</a><a href="/demo/two.txt">第二个文件</a>'.encode()
        elif self.path == "/empty":
            body = b"<title>Empty</title><p>No resources</p>"
        elif self.path == "/dynamic":
            body = b'''<title>Dynamic</title><script>setTimeout(() => {
                const a=document.createElement('a'); a.href='/dynamic.pdf';
                a.textContent='Rendered document'; document.body.appendChild(a);
                fetch('/opaque?token=one%2Btwo'); fetch('/missing.pdf');
            }, 150);</script><body></body>'''
        elif self.path == "/embed":
            frame = f"http://localhost:{self.server.server_port}"
            body = (f'<iframe src="{frame}/frame"></iframe>'
                    f'<a href="{frame}/media-data.pdf?token=frame">嵌入媒体</a>').encode()
        elif self.path == "/frame":
            body = (b"<script>fetch('/opaque?token=one%2Btwo'); "
                    b"fetch('/media-data.pdf?token=frame'); fetch('/attachment')</script>")
        elif self.path == "/many":
            body = ("<title>Many</title>" + "".join(f'<a href="/{i}.pdf">{i}</a>' for i in range(520))).encode()
        elif self.path == "/documents":
            body = b'''<title>Documents</title>
            <link rel="shortcut icon" href="/favicon">
            <link rel="preload" as="font" href="/font?id=2">
            <link rel="preload" as="fetch" type="application/pdf" href="/preload?id=5">
            <link rel="preload" as="script" href="/script.pdf">
            <link rel="canonical" href="/canonical.pdf">
            <object type="application/pdf" title="Embedded PDF" data="/content?sig=x&amp;v=2"></object>
            <embed type="image/png" src="/cover">
            <iframe src="/manual.pdf"></iframe>
            <iframe src="/ignored.pdf" srcdoc="Inline"></iframe>
            <iframe src="/normal-page"></iframe>
            <video><track src="/subtitle" label="English"></video>'''
        elif self.path == "/gbk":
            charset = "gbk"
            body = '<title>中文编码</title><a href="/book.pdf">书籍</a>'.encode(charset)
        elif self.path == "/too-large":
            body = b"<html>" + b" " * (4 * 1024 * 1024) + b"</html>"
        elif self.path not in {"/page", "/", "/dense"}:
            # Discovery must never request linked documents or torrents.
            self.send_response(403)
            self.end_headers()
            return
        else:
            body = '''<html><head><title>测试资源</title><base href="/assets/">
            <meta property="og:image" content="cover.png"></head><body>
            <a href="report.pdf?token=abc#top">报告</a>
            <a href="report.pdf?token=abc#other">重复</a>
            <a href="/download?id=1" download="数据.csv">下载</a>
            <a href="movie.mp4">视频</a><a href="bundle.torrent">种子</a>
            <a href="magnet:?xt=urn:btih:0123456789012345678901234567890123456789">磁力链</a>
            <a href="javascript:alert(1)">无效</a><a href="file:///C:/secret.pdf">无效</a>
            <a href="http://name:password@localhost/secret.pdf">无效</a>
            <img data-src="lazy.webp" srcset="small.jpg 1x, large.jpg 2x">
            <audio src="music.mp3"></audio>
            <script type="application/ld+json">{"@type":"VideoObject","contentUrl":"stream.m3u8","image":"cover.png"}</script>
            </body></html>'''.encode()
            if self.path == "/dense":
                paragraph = b"<article><p>" + (b"fixture text " * 17) + b"</p></article>"
                body = body.replace(b"</body>", paragraph * 5000 + b"</body>")
        self.send_response(200)
        self.send_header("Content-Type", f"text/html; charset={charset}")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class WorkerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
        cls.thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        cls.thread.start()
        cls.base = f"http://127.0.0.1:{cls.server.server_port}"

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        cls.thread.join()

    def worker(self, path, dynamic=False):
        command = [os.environ["SCRAPE_WORKER"]] if os.environ.get("SCRAPE_WORKER") else [sys.executable, str(Path(__file__).with_name("main.py"))]
        result = subprocess.run(command, input=json.dumps({"url": self.base + path, "dynamic": dynamic}),
                                text=True, encoding="utf-8", capture_output=True, timeout=65)
        data = json.loads(result.stdout)
        self.assertEqual(result.returncode, 1 if "error" in data else 0, result.stderr)
        return data

    def app(self, path, *, dynamic=False, download=None, error=None):
        env = dict(os.environ, JIUDOWN_CAPTURE_URL=self.base + path,
                   JIUDOWN_CAPTURE_WORKER=os.environ["SCRAPE_WORKER"])
        for name in ("DYNAMIC", "DOWNLOAD", "EXPECT_ERROR"):
            env.pop("JIUDOWN_CAPTURE_" + name, None)
        if dynamic:
            env["JIUDOWN_CAPTURE_DYNAMIC"] = "1"
        if download:
            env["JIUDOWN_CAPTURE_DOWNLOAD"] = str(download)
        if error:
            env["JIUDOWN_CAPTURE_EXPECT_ERROR"] = error
        result = subprocess.run(
            [env["JIUDOWN_TEST_EXE"], "--exact",
             "scrape::tests::packaged_worker_works_under_process_supervision",
             "--ignored", "--nocapture"], env=env, text=True, encoding="utf-8",
            capture_output=True, timeout=85,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        if not error:
            raw = next(line.removeprefix("JIUDOWN_MANIFEST ") for line in result.stdout.splitlines()
                       if line.startswith("JIUDOWN_MANIFEST "))
            return json.loads(raw)

    def test_static_capture_resolves_redirect_and_encoding(self):
        page = self.worker("/redirect")
        self.assertEqual(page["protocol"], "capture-v1")
        self.assertEqual(page["url"], self.base + "/page")
        self.assertIn("<title>测试资源</title>", page["html"])
        self.assertEqual(page["responses"], [])
        self.assertIn("<title>中文编码</title>", self.worker("/gbk")["html"])

    def test_dynamic_capture_retains_rendered_html_and_response_headers(self):
        page = self.worker("/dynamic", dynamic=True)
        self.assertIn("Rendered document", page["html"])
        media = [response for response in page["responses"] if "/opaque?" in response["url"]]
        self.assertEqual(len(media), 1)
        self.assertEqual(media[0]["mime"], "application/vnd.apple.mpegurl")
        self.assertEqual(media[0]["referer"], self.base + "/dynamic")
        self.assertFalse(any(response["url"].endswith("missing.pdf") for response in page["responses"]))

    def test_capture_rejects_error_and_large_page(self):
        self.assertIn("HTTP 403", self.worker("/forbidden")["error"])
        self.assertIn("4 MiB", self.worker("/too-large")["error"])

    @unittest.skipUnless(os.environ.get("JIUDOWN_TEST_EXE") and os.environ.get("SCRAPE_WORKER"),
                         "requires the Rust test suite and packaged worker")
    def test_app_static_unifies_document_discovery_and_download(self):
        manifest = self.app("/redirect")
        self.assertEqual(manifest["title"], "测试资源")
        resources = manifest["resources"]
        self.assertEqual(len(resources), 10)
        self.assertTrue(all(resource["referer"] == self.base + "/page" for resource in resources))
        self.assertIn("报告", {resource["name"] for resource in resources})
        self.assertIn(self.base + "/assets/report.pdf?token=abc", {resource["url"] for resource in resources})
        self.assertEqual({resource["kind"] for resource in resources}, {"file", "image", "video", "audio", "torrent", "magnet"})
        documents = self.app("/documents")["resources"]
        self.assertEqual(
            {(r["url"].removeprefix(self.base), r["kind"]) for r in documents},
            {("/favicon", "image"), ("/font?id=2", "file"), ("/preload?id=5", "file"),
             ("/content?sig=x&v=2", "file"), ("/cover", "image"),
             ("/manual.pdf", "file"), ("/subtitle", "file")},
        )
        self.assertEqual(self.app("/gbk")["title"], "中文编码")
        with tempfile.TemporaryDirectory() as folder:
            self.app("/demo", download=folder)
            files = [path for path in Path(folder).rglob("*") if path.is_file()]
            self.assertEqual(len(files), 1)
            self.assertEqual(files[0].read_bytes(), b"JiuDown Scrapling integration: /demo/one.txt")

    @unittest.skipUnless(os.environ.get("JIUDOWN_TEST_EXE") and os.environ.get("SCRAPE_WORKER"),
                         "requires the Rust test suite and packaged worker")
    def test_app_preserves_frame_referer_and_observed_mime(self):
        frame = f"http://localhost:{self.server.server_port}"
        result = self.app("/embed", dynamic=True)
        self.assertEqual(
            {(urlsplit(r["url"]).path, r["kind"], r["referer"]) for r in result["resources"]},
            {("/opaque", "video", frame + "/frame"),
             ("/media-data.pdf", "video", frame + "/frame"),
             ("/attachment", "file", frame + "/frame")},
        )
        self.assertTrue(any(r["url"] == frame + "/media-data.pdf?token=frame" for r in result["resources"]))

    @unittest.skipUnless(os.environ.get("JIUDOWN_TEST_EXE") and os.environ.get("SCRAPE_WORKER"),
                         "requires the Rust test suite and packaged worker")
    def test_app_enforces_resource_limit_and_reports_empty_page(self):
        result = self.app("/many")
        self.assertEqual(len(result["resources"]), 500)
        self.assertTrue(result["truncated"])
        self.app("/empty", error="网页没有可下载的资源")


if __name__ == "__main__":
    if "--serve" in sys.argv:
        server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
        print(f"http://127.0.0.1:{server.server_port}/demo", flush=True)
        server.serve_forever()
    else:
        unittest.main()
