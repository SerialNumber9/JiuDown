"""Compare Rust and ffprobe metadata for direct MP4, then verify saved media."""

import argparse
import hashlib
import json
import os
import re
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import parse_qs, urlencode, urlsplit

from measure_discovery import measure
from verify_hls import run

SIGNATURE = "one/two+three="
QUERY = urlencode({"signature": SIGNATURE})


class Fixture(BaseHTTPRequestHandler):
    def do_HEAD(self):
        self.respond()

    def do_GET(self):
        self.respond()

    def respond(self):
        target = urlsplit(self.path)
        if (target.path not in {"/clip.mp4", "/signed"} or parse_qs(target.query) != {"signature": [SIGNATURE]}
                or self.headers.get("Referer") != self.server.referer):
            self.send_error(403)
            return
        data = self.server.data
        first, last = 0, len(data) - 1
        status = 200
        requested = self.headers.get("Range")
        if requested:
            match = re.fullmatch(r"bytes=(\d+)-(\d*)", requested)
            if not match:
                self.send_error(416)
                return
            first = int(match[1])
            last = min(last, int(match[2])) if match[2] else last
            if not 0 <= first <= last:
                self.send_error(416)
                return
            status = 206
        validator = self.headers.get("If-Match")
        self.server.requests.append((self.command, target.path, requested, validator))
        if validator and self.server.mutate:
            self.send_error(412)
            return
        self.send_response(status)
        self.send_header("Content-Type", self.server.mime)
        if self.server.etag:
            self.send_header("ETag", '"fixture-version"')
        self.send_header("Content-Length", str(last - first + 1))
        if self.server.mime != "application/octet-stream":
            self.send_header("Content-Disposition", 'attachment; filename="clip.mp4"')
        if status == 206:
            self.send_header("Content-Range", f"bytes {first}-{last}/{len(data)}")
        self.end_headers()
        if self.command == "GET":
            try:
                self.wfile.write(memoryview(data)[first:last + 1])
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                pass

    def log_message(self, *_):
        pass


def cases(server, binary, suite, root, samples, fast, tail):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = f"{base}/source"
    records = {}
    for route, label, kind, engine, use_tail in (
        ("clip.mp4", "native_mp4", 0, "native", False),
        ("clip.mp4", "ffprobe_mp4", 0, "ffprobe", False),
        ("clip.mp4", "ytdlp_mp4", 0, "ytdlp", False),
        ("signed", "native_generic_mp4", 0, "native", False),
        ("clip.mp4", "native_tail_mp4", 0, "native", True),
        ("clip.mp4", "ffprobe_tail_mp4", 0, "ffprobe", True),
        ("clip.mp4", "fallback_etag_changed", 0, "fallback", True),
        ("clip.mp4", "fallback_no_etag", 0, "fallback", True),
        ("signed", "native_mime_wav", 3, "native", False),
    ):
        server.data = tail if use_tail else fast
        server.etag = label != "fallback_no_etag"
        server.mutate = label == "fallback_etag_changed"
        server.mime = "application/octet-stream" if label == "native_generic_mp4" else "video/mp4"
        expected = hashlib.sha256(server.data).hexdigest()
        rows = []
        for index in range(samples if engine in {"native", "ffprobe", "ytdlp"} and route == "clip.mp4" else 1):
            server.requests = []
            output = root / f"{label}-{index}"
            env = dict(
                os.environ, JIUDOWN_MP4_URL=f"{base}/{route}?{QUERY}", JIUDOWN_MP4_REFERER=server.referer,
                JIUDOWN_MP4_OUT=str(output), JIUDOWN_MP4_FORMAT=str(kind), JIUDOWN_MP4_ENGINE=engine,
                JIUDOWN_MP4_FFMPEG=str(binary / "ffmpeg.exe"), JIUDOWN_MP4_YTDLP=str(binary / "yt-dlp.exe"),
            )
            if engine != "ytdlp":
                env["JIUDOWN_MP4_TITLE"] = "JiuDown Test"
                env["JIUDOWN_MP4_LABEL"] = "180P 高帧率"
            try:
                elapsed, rss, text = measure(
                    [suite, "--exact", "core::progressive::tests::mp4_fixture", "--ignored", "--nocapture"], env=env
                )
            except RuntimeError as error:
                raise RuntimeError(f"{label}: {error}") from error
            target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in text.splitlines()
                               if line.startswith("JIUDOWN_OUTPUT ")))
            requests = [(method, byte_range, validator) for method, _, byte_range, validator in server.requests]
            if label == "native_mp4":
                assert requests == [("GET", "bytes=0-16383", None), ("HEAD", None, None), ("GET", None, None)], requests
            if label == "native_generic_mp4":
                assert requests == [("HEAD", None, None), ("GET", "bytes=0-16383", None), ("HEAD", None, None), ("GET", None, None)], requests
            if label == "native_tail_mp4":
                request, movie, head, download = requests
                assert head == ("HEAD", None, None), requests
                assert request == ("GET", "bytes=0-16383", None) and download == ("GET", None, None), requests
                assert movie[0] == "GET" and int(movie[1].split("=")[1].split("-")[0]) > 16_383 and movie[2] == '"fixture-version"', requests
            if label == "fallback_etag_changed":
                assert any(validator == '"fixture-version"' for _, _, validator in requests), requests
            if label == "fallback_no_etag":
                assert all(validator is None for _, _, validator in requests), requests
            if kind == 0:
                assert target.suffix == ".mp4" and hashlib.sha256(target.read_bytes()).hexdigest() == expected
            else:
                assert any(method == "HEAD" and path == "/signed" for method, path, _, _ in server.requests)
                data = json.loads(run([
                    str(binary / "ffprobe.exe"), "-v", "error", "-of", "json", "-show_streams", str(target),
                ]))
                assert target.suffix == ".wav" and len(data["streams"]) == 1
                assert data["streams"][0]["codec_name"] == "pcm_s16le"
            rows.append([round(elapsed, 2), round(rss, 2)])
        records[label] = {"median_ms": median(row[0] for row in rows),
                          "median_peak_tree_rss_mib": median(row[1] for row in rows),
                          "raw_ms_rss_mib": rows}
    records["faststart_bytes_sha256"] = hashlib.sha256(fast).hexdigest()
    records["tail_bytes_sha256"] = hashlib.sha256(tail).hexdigest()
    return records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", required=True, type=Path)
    parser.add_argument("--test-exe", required=True, type=Path)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binary = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-mp4-") as folder:
        root = Path(folder)
        source = root / "fast.mp4"
        tail = root / "tail.mp4"
        generate = [
            str(binary / "ffmpeg.exe"), "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc2=s=320x180:r=60",
            "-f", "lavfi", "-i", "sine=frequency=440", "-t", "3",
            "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac", "-ac", "2",
            "-metadata", "title=JiuDown Test",
        ]
        run([*generate, "-movflags", "+faststart", str(source)])
        run([*generate, str(tail)])
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                result = cases(server, binary, str(args.test_exe.resolve()), root, args.samples,
                               source.read_bytes(), tail.read_bytes())
            finally:
                server.shutdown()
                thread.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
