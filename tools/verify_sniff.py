"""Exercise ambiguous HTTP representations and publication through JiuDown."""

import argparse
import base64
import io
import json
import os
import re
import tempfile
import threading
import zipfile
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import urlsplit

from measure_discovery import measure
from verify_hls import run


MIME_BINARY = "application/octet-stream"
PDF = b"%PDF-1.4\n1 0 obj\n<</Type /Catalog>>\nendobj\n%%EOF\n"
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X1ioAAAAASUVORK5CYII=")
HLS = b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=250000,RESOLUTION=320x180\nclip.m3u8\n"
DASH = b"""<?xml version='1.0'?>
<!-- example -->
<MPD xmlns='urn:mpeg:dash:schema:mpd:2011' type='static' mediaPresentationDuration='PT2S'>
  <Period><AdaptationSet mimeType='video/mp4'>
    <SegmentTemplate timescale='1' duration='1' initialization='init.mp4' media='clip-$Number$.m4s'/>
    <Representation id='low' height='180' bandwidth='250000'/>
  </AdaptationSet></Period>
</MPD>"""
TORRENT = b"d4:infod6:lengthi4e4:name4:test12:piece lengthi4e6:pieces20:" + b"0" * 20 + b"ee"
TORRENT_V2 = (b"d4:infod9:file treed4:testd0:d6:lengthi4e11:pieces root32:" + b"0" * 32
              + b"eee12:meta versioni2e4:name4:test12:piece lengthi16384eee")


@dataclass(frozen=True)
class Case:
    name: str
    mime: str | None
    data: bytes
    expected: str = "download"
    suffix: str = ""
    kind: str = "file"
    behavior: str = "range"


class Fixture(BaseHTTPRequestHandler):
    def do_HEAD(self):
        self.respond()

    def do_GET(self):
        self.respond()

    def respond(self):
        split = urlsplit(self.path)
        if split.path != "/blob" or split.query != "signature=one%2Btwo" or self.headers.get("Referer") != self.server.referer:
            self.send_error(403)
            return
        case = self.server.case
        requested = self.headers.get("Range")
        self.server.requests.append((self.command, requested))
        if self.command == "HEAD" and case.behavior == "get-only":
            self.send_response(405)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        data = PNG if case.expected == "changed" and not requested and self.command == "GET" else case.data
        first, last = 0, len(data) - 1
        status = 200
        if requested and case.behavior != "ignore":
            interval = re.fullmatch(r"bytes=(\d+)-(\d*)", requested)
            if not interval:
                self.send_error(416)
                return
            first = int(interval[1])
            last = min(last, int(interval[2])) if interval[2] else last
            if not 0 <= first <= last < len(data):
                self.send_error(416)
                return
            status = 206
        self.send_response(status)
        if case.mime:
            self.send_header("Content-Type", case.mime)
        if case.behavior == "attachment":
            self.send_header("Content-Disposition", 'attachment; filename="original.pdf"')
        self.send_header("Content-Length", str(last - first + 1))
        if status == 206:
            start = first + int(case.behavior == "invalid" and first == 0)
            self.send_header("Content-Range", f"bytes {start}-{last}/{len(data)}")
        self.end_headers()
        if self.command == "GET":
            try:
                if case.behavior == "ignore" and requested:
                    self.wfile.write(memoryview(data)[:16384])
                    self.wfile.flush()
                    self.server.bounded_before_full = self.server.full_started.wait(2)
                    self.server.probe_finished.set()
                    return
                if case.behavior == "ignore":
                    self.server.full_started.set()
                self.wfile.write(memoryview(data)[first:last + 1])
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                pass

    def log_message(self, *_):
        pass


def examples(root, binary):
    zipped = io.BytesIO()
    with zipfile.ZipFile(zipped, "w") as archive:
        archive.writestr("example.txt", "Rust sample")
    ffmpeg = binary / "ffmpeg.exe"
    audio = root / "clip.mp3"
    video = root / "clip.mp4"
    run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "sine=frequency=660", "-t", "1", "-ac", "2", audio])
    run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180", "-t", "1",
         "-c:v", "libx264", "-preset", "ultrafast", video])
    return [
        Case("pdf_ambiguous", MIME_BINARY, PDF, suffix=".pdf"),
        Case("pdf_typed", "application/pdf", PDF, suffix=".pdf", behavior="attachment"),
        Case("font_typed", "font/woff2", b"wOF2\0font fixture"),
        Case("subtitle_typed", "text/vtt; charset=utf-8", b"WEBVTT\n\n00:00.000 --> 00:01.000\nText\n"),
        Case("pdf_get_only", MIME_BINARY, PDF, suffix=".pdf", behavior="get-only"),
        Case("png_missing_type", None, PNG, suffix=".png", kind="image"),
        Case("pdf_ignored_range", MIME_BINARY, PDF + b" " * 20_000, suffix=".pdf", behavior="ignore"),
        Case("png_invalid_range", MIME_BINARY, PNG, suffix=".png", kind="image", behavior="invalid"),
        Case("zip_ambiguous", MIME_BINARY, zipped.getvalue(), suffix=".zip"),
        Case("unknown_original", MIME_BINARY, b"unknown format\0\x10\x20"),
        Case("ordinary_playlist", "text/plain", b"#EXTM3U\ntrack.mp3\n"),
        Case("changed_format", MIME_BINARY, PDF, expected="changed"),
        Case("html_ambiguous", "text/plain", b"<!doctype html><title>Test</title><a href='/linked.pdf'>Report</a>", expected="page"),
        Case("hls_ambiguous", "text/plain", HLS, expected="hls"),
        Case("hls_invalid_original", "text/plain", b"#EXTM3U\n#EXT-X-WRONG\n", behavior="range"),
        Case("dash_ambiguous", "application/xml", DASH, expected="dash"),
        Case("audio_ambiguous", MIME_BINARY, audio.read_bytes(), expected="audio"),
        Case("mp4_ambiguous", MIME_BINARY, video.read_bytes(), expected="mp4"),
        Case("torrent_ambiguous", MIME_BINARY, TORRENT, expected="torrent"),
        Case("torrent_v2_ambiguous", MIME_BINARY, TORRENT_V2, expected="torrent"),
    ]


def verify(server, cases, binary, suite, root, samples):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = f"{base}/source"
    prefix = "bytes=0-16383"
    outcomes = {}
    for case in cases:
        server.case = case
        rows = []
        for index in range(samples if case.name in {"pdf_ambiguous", "pdf_typed"} else 1):
            server.requests = []
            server.full_started = threading.Event()
            server.probe_finished = threading.Event()
            server.bounded_before_full = False
            output = root / f"{case.name}-{index}"
            folder = binary if case.expected == "mp4" else root / "absent"
            env = dict(
                os.environ, JIUDOWN_SNIFF_URL=f"{base}/blob?signature=one%2Btwo", JIUDOWN_SNIFF_REFERER=server.referer,
                JIUDOWN_SNIFF_OUT=str(output), JIUDOWN_SNIFF_EXPECT=case.expected,
                JIUDOWN_SNIFF_KIND=case.kind, JIUDOWN_SNIFF_YTDLP=str(folder / "unavailable.exe"),
            )
            ms, rss, stdout = measure([suite, "--exact", "core::resolver::tests::file_signature_fixture", "--ignored", "--nocapture"], env=env)
            if case.expected == "download":
                destination = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                                        if line.startswith("JIUDOWN_OUTPUT ")))
                assert destination.suffix == case.suffix and destination.read_bytes() == case.data, (case.name, destination)
            if case.name in {"pdf_typed", "font_typed", "subtitle_typed"}:
                assert server.requests == [("HEAD", None), ("GET", None)], server.requests
            elif case.name == "audio_ambiguous" or case.expected == "torrent":
                assert server.requests == [("HEAD", None), ("GET", prefix)], (case.name, server.requests)
            elif case.name in {"hls_ambiguous", "dash_ambiguous", "html_ambiguous", "pdf_ambiguous", "pdf_get_only", "changed_format"}:
                assert server.requests == [("HEAD", None), ("GET", prefix), ("GET", None)], (case.name, server.requests)
            elif case.name == "png_invalid_range":
                assert server.requests == [("HEAD", None), ("GET", prefix), ("GET", None), ("GET", None)], server.requests
            elif case.name == "pdf_ignored_range":
                assert server.probe_finished.wait(2) and server.bounded_before_full, "prefix probe waited for the whole response"
            rows.append((ms, rss))
        outcomes[case.name] = {"median_ms": round(median(row[0] for row in rows), 2),
                               "median_peak_tree_rss_mib": round(median(row[1] for row in rows), 2)}
    return outcomes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binary = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-sniff-") as folder:
        root = Path(folder)
        cases = examples(root, binary)
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                print(json.dumps(verify(server, cases, binary, args.test_exe.resolve(), root, args.samples), indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
