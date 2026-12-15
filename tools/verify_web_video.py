"""Check native WebM/Matroska routing, bytes, conversion, and process overhead."""

import argparse
import hashlib
import json
import os
import re
import tempfile
import threading
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import parse_qs, urlencode, urlsplit

from measure_discovery import measure
from verify_hls import run


QUERY = urlencode({"sig": "one/two+three="})


class Fixture(BaseHTTPRequestHandler):
    def respond(self):
        url = urlsplit(self.path)
        if (url.path != self.server.path or parse_qs(url.query) != {"sig": ["one/two+three="]}
                or self.headers.get("Referer") != self.server.referer):
            self.send_error(403)
            return
        requested = self.headers.get("Range")
        data = self.server.data
        if self.server.replacement is not None and self.command == "GET" and not requested:
            data = self.server.replacement
        first, last = 0, len(data) - 1
        if requested:
            valid = re.fullmatch(r"bytes=(\d+)-(\d*)", requested)
            if not valid:
                self.send_error(416)
                return
            first = int(valid[1])
            if valid[2]:
                last = min(last, int(valid[2]))
            if not 0 <= first <= last:
                self.send_error(416)
                return
        self.server.requests.append((self.command, requested))
        self.send_response(206 if requested else 200)
        self.send_header("Content-Type", self.server.mime)
        self.send_header("Content-Length", str(last - first + 1))
        if requested:
            self.send_header("Content-Range", f"bytes {first}-{last}/{len(data)}")
        self.end_headers()
        if self.command == "GET":
            try:
                self.wfile.write(memoryview(data)[first:last + 1])
            except (ConnectionError, OSError):
                pass

    do_GET = do_HEAD = respond

    def log_message(self, *_):
        pass


@dataclass(frozen=True)
class Case:
    name: str
    source: str
    path: str
    mime: str
    mode: str = "native"
    format_index: int = 4
    extension: str | None = None
    codecs: tuple[str, ...] = ()


def fixture_files(root, ffmpeg):
    base = [str(ffmpeg), "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc2=s=320x180:r=60"]
    title = ["-metadata", "title=JiuDown Video"]
    audio = ["-f", "lavfi", "-i", "sine=frequency=440", "-ac", "2"]
    settings = {
        "webm": [*audio, "-c:v", "libvpx-vp9", "-deadline", "realtime", "-c:a", "libopus"],
        "mkv": [*audio, "-c:v", "libx264", "-preset", "ultrafast", "-c:a", "aac"],
        "silent": ["-c:v", "libvpx-vp9", "-deadline", "realtime", "-live", "1"],
    }
    sources = {}
    for kind, options in settings.items():
        path = root / ("silent.webm" if kind == "silent" else f"sample.{kind}")
        run([*base, *options, "-t", "2", *title, str(path)])
        sources[kind] = path.read_bytes()
    return sources


def cases(server, root, binary, suite, samples, sources):
    origin = f"http://127.0.0.1:{server.server_port}"
    server.referer = origin + "/source"
    results = {}
    for case in (
        Case("native_webm", "webm", "/clip.webm", "video/webm"),
        Case("compat_webm", "webm", "/clip.webm", "video/webm", "ytdlp", 0),
        Case("native_typed", "webm", "/signed", "video/webm"),
        Case("native_generic_mkv", "mkv", "/signed", "application/octet-stream"),
        Case("native_silent", "silent", "/clip.webm", "video/webm", "silent"),
        Case("encode_mp4", "webm", "/clip.webm", "video/webm", "native", 0, "mp4", ("h264", "aac")),
        Case("remux_flv", "mkv", "/clip.mkv", "video/x-matroska", "native", 1, "flv", ("h264", "aac")),
        Case("export_wav", "webm", "/clip.webm", "video/webm", "native", 3, "wav", ("pcm_s16le",)),
        Case("changed", "webm", "/clip.webm", "video/webm", "changed"),
    ):
        server.path, server.mime = case.path, case.mime
        server.data = sources[case.source]
        server.replacement = sources["mkv"] if case.mode == "changed" else None
        container = "webm" if case.source == "silent" else case.source
        rows = []
        count = samples if case.name in {"native_webm", "compat_webm"} else 1
        for index in range(count):
            server.requests = []
            env = dict(os.environ, JIUDOWN_WEB_VIDEO_URL=f"{origin}{case.path}?{QUERY}",
                       JIUDOWN_WEB_VIDEO_REFERER=server.referer, JIUDOWN_WEB_VIDEO_OUT=str(root / f"{case.name}-{index}"),
                       JIUDOWN_WEB_VIDEO_CONTAINER=container, JIUDOWN_WEB_VIDEO_ENGINE=case.mode,
                       JIUDOWN_WEB_VIDEO_FORMAT=str(case.format_index), JIUDOWN_WEB_VIDEO_YTDLP=str(binary / "yt-dlp.exe"),
                       JIUDOWN_WEB_VIDEO_FFMPEG=str(binary / "ffmpeg.exe"))
            try:
                elapsed, peak, output = measure(
                    [suite, "--exact", "core::web_video::tests::web_video_fixture", "--ignored", "--nocapture"], env=env)
            except RuntimeError as error:
                raise RuntimeError(f"{case.name}: {error}") from error
            if case.mode != "ytdlp":
                expected = [("GET", "bytes=0-16383"), ("HEAD", None), ("GET", None)]
                if case.path == "/signed":
                    expected.insert(0, ("HEAD", None))
                assert server.requests == expected, (case.name, server.requests)
            if case.mode != "changed":
                target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in output.splitlines()
                                   if line.startswith("JIUDOWN_OUTPUT ")))
                assert target.suffix == f".{case.extension or container}", target
                if case.extension is None:
                    assert target.read_bytes() == server.data, case.name
                else:
                    streams = json.loads(run([str(binary / "ffprobe.exe"), "-v", "error", "-of", "json",
                                             "-show_streams", str(target)]))["streams"]
                    assert tuple(stream["codec_name"] for stream in streams) == case.codecs, streams
                    assert all(stream["height"] == 180 for stream in streams if stream["codec_type"] == "video")
                    if case.extension == "wav":
                        assert streams[0]["channels"] == 2
                    if case.name == "remux_flv":
                        hashes = [str(binary / "ffprobe.exe"), "-v", "error", "-select_streams", "v:0",
                                  "-show_packets", "-show_data_hash", "sha256", "-show_entries",
                                  "packet=data_hash", "-of", "csv=p=0"]
                        before = run([*hashes, str(root / "sample.mkv")])
                        assert before and run([*hashes, str(target)]) == before
            rows.append((elapsed, peak))
        results[case.name] = {"median_ms": round(median(row[0] for row in rows), 2),
                              "median_peak_tree_rss_mib": round(median(row[1] for row in rows), 2)}
    results["source_webm_sha256"] = hashlib.sha256(sources["webm"]).hexdigest()
    results["source_mkv_sha256"] = hashlib.sha256(sources["mkv"]).hexdigest()
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binary = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-web-video-") as folder:
        root = Path(folder)
        sources = fixture_files(root, binary / "ffmpeg.exe")
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                result = cases(server, root, binary, str(args.test_exe.resolve()), args.samples, sources)
            finally:
                server.shutdown()
                worker.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
