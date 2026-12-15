import json
import os
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path in {"/demo/one.txt", "/demo/two.txt"}:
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
        if self.path == "/demo":
            body = '<title>网页抓取测试</title><a href="/demo/one.txt">第一个文件</a><a href="/demo/two.txt">第二个文件</a>'.encode()
        elif self.path == "/placeholder":
            body = b"""<title>Cover</title>
            <meta property="og:image" content="//i0.hdslb.com/bfs/archive/transparent.png@1200w">
            <img src="//s.pximg.net/www/images/pixiv_logo20250128.png">
            <meta name="twitter:image" content="/cover.jpg">"""
        elif self.path == "/empty":
            body = b"<title>Empty</title><p>No resources</p>"
        elif self.path == "/dynamic":
            body = b'''<title>Dynamic</title><script>setTimeout(() => {
                const a=document.createElement('a'); a.href='/dynamic.pdf';
                a.textContent='Rendered document'; document.body.appendChild(a);
            }, 150);</script><body></body>'''
        elif self.path == "/many":
            body = ("<title>Many</title>" + "".join(f'<a href="/{i}.pdf">{i}</a>' for i in range(520))).encode()
        elif self.path not in {"/page", "/"}:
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
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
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

    def test_static_resources_redirect_dedup_and_referer(self):
        result = self.worker("/redirect")
        self.assertNotIn("error", result, result)
        self.assertEqual(result["title"], "测试资源")
        resources = result["resources"]
        self.assertEqual(len(resources), 10, resources)
        self.assertIn("报告", {resource["name"] for resource in resources})
        urls = {resource["url"] for resource in resources}
        self.assertIn(self.base + "/assets/report.pdf?token=abc", urls)
        self.assertIn(self.base + "/assets/stream.m3u8", urls)
        self.assertIn(self.base + "/assets/large.jpg", urls)
        self.assertTrue(all(resource["referer"] == self.base + "/page" for resource in resources))
        self.assertEqual({resource["kind"] for resource in resources}, {"file", "image", "video", "audio", "torrent", "magnet"})
        self.assertFalse(result["truncated"])

    def test_dynamic_rendered_resource(self):
        result = self.worker("/dynamic", dynamic=True)
        self.assertNotIn("error", result, result)
        self.assertIn(self.base + "/dynamic.pdf", {resource["url"] for resource in result["resources"]})

    def test_placeholder_fallback(self):
        result = self.worker("/placeholder")
        self.assertEqual([r["url"] for r in result["resources"]], [self.base + "/cover.jpg"])

    def test_empty_page_reports_error(self):
        self.assertIn("error", self.worker("/empty"))

    def test_bounded_resource_count(self):
        result = self.worker("/many")
        self.assertEqual(len(result["resources"]), 500)
        self.assertTrue(result["truncated"])


if __name__ == "__main__":
    if "--serve" in sys.argv:
        server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
        print(f"http://127.0.0.1:{server.server_port}/demo", flush=True)
        server.serve_forever()
    else:
        unittest.main()
