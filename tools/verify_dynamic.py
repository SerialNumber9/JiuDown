"""Compare Rust and Scrapling discovery on a real browser and local dynamic pages."""

import argparse
import base64
import json
import os
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import quote, urlsplit

from measure_discovery import measure


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/redirect":
            self.send_response(302)
            self.send_header("Location", "/sub/page")
            self.end_headers()
            return
        if path == "/sub/page":
            body = b"""
                <!doctype html><meta charset="utf-8"><title>Dynamic fixture</title>
                <body><main></main><script>
                  setTimeout(() => {
                    const anchor = document.createElement("a");
                    anchor.href = './report.pdf?signature=one%2Btwo&keep=1';
                    anchor.textContent = "Report loaded by JS";
                    document.querySelector('main').append(anchor);
                    fetch('/stream.mp4?variant=normal');
                    fetch('/opaque?type=hls');
                    fetch('/background.json');
                  }, 200);
                </script></body>"""
            self.respond(200, "text/html; charset=utf-8", body)
        elif path == "/embed":
            port = self.server.server_port
            self.respond(200, "text/html", f'<title>Embedded media</title><iframe src="http://localhost:{port}/frame"></iframe>'.encode())
        elif path == "/frame":
            self.respond(200, "text/html", b'<script>fetch("/stream.mp4?from=frame")</script>')
        elif path == "/hash":
            self.respond(200, "text/html", b'''<body><script>
                if (location.hash === "#route") {
                    const anchor = document.createElement("a");
                    anchor.href = "/route.pdf";
                    document.body.append(anchor);
                }
                </script></body>''')
        elif path == "/stream.mp4":
            self.respond(200, "video/mp4", b"media fixture")
        elif path == "/opaque":
            self.respond(200, "application/vnd.apple.mpegurl", b"#EXTM3U\n")
        elif path == "/background.json":
            self.respond(200, "application/json", b'{"status":"ok"}')
        elif path == "/missing":
            self.respond(404, "text/html", b'<a href="looks-like-a-file.pdf">error page</a>')
        elif path == "/empty":
            self.respond(200, "text/html", b"<title>Empty fixture</title><p>No resources.</p>")
        else:
            self.respond(404, "text/plain", b"not found")

    def respond(self, status, mime, body):
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class ProxyFixture(Fixture):
    def do_GET(self):
        if urlsplit(self.path).hostname != "fixture.invalid":
            self.respond(403, "text/plain", b"fixture proxy")
            return
        expected = "Basic " + base64.b64encode(b"fixture:sample+pass").decode("ascii")
        assert not self.headers.get("Authorization")
        if self.headers.get("Proxy-Authorization") != expected:
            self.server.challenges += 1
            self.send_response(407)
            self.send_header("Proxy-Authenticate", 'Basic realm="JiuDown fixture"')
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        self.server.authorized += 1
        super().do_GET()


def native(suite, url, error=None, proxy=None):
    env = dict(os.environ, JIUDOWN_DYNAMIC_URL=url)
    if error:
        env["JIUDOWN_DYNAMIC_EXPECT_ERROR"] = error
    if proxy:
        env["JIUDOWN_DYNAMIC_PROXY"] = proxy
    elapsed, rss, out = measure(
        [suite, "--exact", "dynamic_page::tests::browser_fixture", "--ignored", "--nocapture"], env=env
    )
    if error:
        return elapsed, rss, None
    manifest = next(line.removeprefix("JIUDOWN_MANIFEST ") for line in out.splitlines()
                    if line.startswith("JIUDOWN_MANIFEST "))
    return elapsed, rss, json.loads(manifest)


def cases(server, suite, worker, samples):
    base = f"http://127.0.0.1:{server.server_port}"
    url = f"{base}/redirect"
    document = f"{base}/sub/page"
    resources = {
        f"{base}/sub/report.pdf?signature=one%2Btwo&keep=1": "file",
        f"{base}/stream.mp4?variant=normal": "video",
        f"{base}/opaque?type=hls": "video",
    }
    before = set(Path(tempfile.gettempdir()).glob("jiudown-browser-*"))
    metrics = {name: [] for name in ("native", "scrapling")}
    for _ in range(samples):
        elapsed, rss, result = native(suite, url)
        assert result["title"] == "Dynamic fixture"
        assert {item["url"]: item["kind"] for item in result["resources"]} == resources, result
        assert all(item["referer"] == document for item in result["resources"]), result
        metrics["native"].append((elapsed, rss))

        elapsed, rss, raw = measure([worker], {"url": url, "dynamic": True})
        baseline = json.loads(raw)
        assert baseline["title"] == result["title"], baseline
        assert all(resources.get(item["url"]) == item["kind"] for item in baseline["resources"]), baseline
        assert set(resources) - {f"{base}/opaque?type=hls"} <= {item["url"] for item in baseline["resources"]}, baseline
        metrics["scrapling"].append((elapsed, rss))
    native(suite, f"{base}/missing", error="HTTP 404")
    native(suite, f"{base}/empty", error="没有发现")
    _, _, framed = native(suite, f"{base}/embed")
    frame_base = f"http://localhost:{server.server_port}"
    assert {(item["url"], item["referer"]) for item in framed["resources"]} == {
        (f"{frame_base}/stream.mp4?from=frame", f"{frame_base}/frame")
    }, framed
    _, _, routed = native(suite, f"{base}/hash#route")
    assert {(item["url"], item["referer"]) for item in routed["resources"]} == {
        (f"{base}/route.pdf", f"{base}/hash"),
    }, routed
    check_proxy(suite)
    assert set(Path(tempfile.gettempdir()).glob("jiudown-browser-*")) == before, "left browser profiles"
    return {
        name: {
            "median_ms": round(median(item[0] for item in rows), 2),
            "median_peak_tree_rss_mib": round(median(item[1] for item in rows), 2),
            "raw_ms_rss_mib": [[round(x, 2) for x in row] for row in rows],
        }
        for name, rows in metrics.items()
    }


def check_proxy(suite):
    with ThreadingHTTPServer(("127.0.0.1", 0), ProxyFixture) as server:
        server.challenges = 0
        server.authorized = 0
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            encoded = quote("sample+pass", safe="")
            _, _, result = native(
                suite, "http://fixture.invalid/redirect",
                proxy=f"http://fixture:{encoded}@127.0.0.1:{server.server_port}",
            )
            assert server.challenges and server.authorized >= 4
            assert {item["kind"] for item in result["resources"]} == {"file", "video"}
            assert all(item["referer"] == "http://fixture.invalid/sub/page" for item in result["resources"])
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            result = cases(server, str(args.test_exe.resolve()), str(args.baseline.resolve()), args.samples)
        finally:
            server.shutdown()
            thread.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
