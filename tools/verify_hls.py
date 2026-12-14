"""Run the JiuDown HLS routes against real video with two signed variants."""
import argparse
import json
import os
import re
import subprocess
import tempfile
import threading
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import parse_qs, urlencode, urlsplit

from measure_discovery import measure

SIGNED_VALUE = "a/b+c="
QUERY = urlencode({"token": SIGNED_VALUE})


class Fixture(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".m3u8": "application/vnd.apple.mpegurl"}

    def do_GET(self):
        self.handle_media(super().do_GET)

    def do_HEAD(self):
        self.handle_media(super().do_HEAD)

    def log_message(self, *_):
        pass

    def handle_media(self, serve):
        parsed = urlsplit(self.path)
        self.server.requests.append((self.command, self.path))
        if self.headers.get("Referer") != self.server.referer or parse_qs(parsed.query) != {"token": [SIGNED_VALUE]}:
            self.send_error(403)
            return
        if parsed.path == "/range-playlist":
            # Exercise HLS sniffing on a URL with no extension.
            self.path = f"/ranges.m3u8?{QUERY}"
        if parsed.path.endswith("/shared.mp4"):
            data = Path(self.translate_path(self.path)).read_bytes()
            interval = re.fullmatch(r"bytes=(\d+)-(\d+)", self.headers.get("Range", ""))
            if not interval:
                self.send_error(416)
                return
            begin, end = (int(value) for value in interval.groups())
            if not 0 <= begin <= end < len(data):
                self.send_error(416)
                return
            self.server.ranges.append((begin, end))
            self.send_response(206)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("Content-Range", f"bytes {begin + int(self.server.wrong_range)}-{end}/{len(data)}")
            self.send_header("Content-Length", str(end - begin + 1))
            self.end_headers()
            if self.command == "GET":
                self.wfile.write(data[begin:end + 1])
            return
        serve()


def run(command, **kwargs):
    return subprocess.run(command, check=True, capture_output=True, timeout=60, **kwargs).stdout


def generate(ffmpeg, root):
    for width, height in ((320, 180), (640, 360)):
        directory = root / str(height)
        directory.mkdir()
        run([
            ffmpeg, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", f"testsrc2=s={width}x{height}:r=24",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100",
            "-t", "3", "-c:v", "libx264", "-preset", "ultrafast",
            "-g", "24", "-sc_threshold", "0", "-c:a", "aac", "-ac", "2",
            "-hls_time", "1", "-hls_list_size", "0", "-hls_segment_filename",
            str(directory / "%02d.ts"), str(directory / "playlist.m3u8"),
        ])
        child = directory / "playlist.m3u8"
        child.write_text("\n".join(
            f"{line}?{QUERY}" if line.endswith(".ts") else line
            for line in child.read_text().splitlines()
        ) + "\n", encoding="utf-8")
    (root / "master.m3u8").write_text(
        "#EXTM3U\n"
        '#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=320x180,CODECS="avc1.42c00d,mp4a.40.2"\n'
        f"180/playlist.m3u8?{QUERY}\n"
        '#EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=640x360,CODECS="avc1.42c01e,mp4a.40.2"\n'
        f"360/playlist.m3u8?{QUERY}\n",
        encoding="utf-8",
    )
    fmp4 = root / "ranges"
    fmp4.mkdir()
    run([
        ffmpeg, "-hide_banner", "-loglevel", "error",
        "-f", "lavfi", "-i", "testsrc2=s=320x180:r=24",
        "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100",
        "-t", "3", "-c:v", "libx264", "-preset", "ultrafast",
        "-g", "24", "-sc_threshold", "0", "-c:a", "aac", "-ac", "2",
        "-hls_time", "1", "-hls_list_size", "0", "-hls_segment_type", "fmp4",
        "-hls_flags", "single_file", "-hls_segment_filename", str(fmp4 / "shared.mp4"),
        str(fmp4 / "playlist.m3u8"),
    ])
    ranged = fmp4 / "playlist.m3u8"
    text = ranged.read_text()
    ranges = iter(re.findall(r"#EXT-X-BYTERANGE:\d+@\d+", text))
    next(ranges)  # The second media segment will test implicit offsets.
    second = next(ranges)
    text = text.replace(second, second.split("@", 1)[0], 1)
    ranged.write_text(text.replace("shared.mp4", f"shared.mp4?{QUERY}"), encoding="utf-8")
    (root / "ranges.m3u8").write_text(
        "#EXTM3U\n"
        '#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=320x180,CODECS="avc1.42c00d,mp4a.40.2"\n'
        f"ranges/playlist.m3u8?{QUERY}\n",
        encoding="utf-8",
    )


def verify(root, server, binary, suite, args):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = base + "/watch"
    results = {}
    video_checksum = None
    # Every run goes through the same Rust entry points used by the application.
    for engine, height, kind, channel, ranged in (
        ("native", 180, 0, 1, False), ("ytdlp", 180, 0, 1, False),
        ("native", 180, 1, 1, False), ("native", 360, 2, 0, False),
        ("native", 360, 3, 0, False), ("native", 180, 0, 1, True),
    ):
        samples = []
        for index in range(args.samples if kind == 0 and not ranged else 1):
            server.requests.clear()
            server.ranges.clear()
            out = root / f"{engine}-{kind}-{ranged}-{index}"
            env = dict(
                os.environ,
                JIUDOWN_HLS_URL=f"{base}/{'range-playlist' if ranged else 'master.m3u8'}?{QUERY}",
                JIUDOWN_HLS_REFERER=server.referer,
                JIUDOWN_HLS_OUT=str(out),
                JIUDOWN_HLS_FFMPEG=str(binary / "ffmpeg.exe"),
                JIUDOWN_HLS_YTDLP=str(binary / "yt-dlp.exe"),
                JIUDOWN_HLS_ENGINE=engine,
                JIUDOWN_HLS_HEIGHT=str(height),
                JIUDOWN_HLS_FORMAT=str(kind),
                JIUDOWN_HLS_CHANNEL=str(channel),
            )
            ms, rss, stdout = measure([suite, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"], env=env)
            output = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                               if line.startswith("JIUDOWN_OUTPUT ")))
            data = json.loads(run([
                str(binary / "ffprobe.exe"), "-v", "error", "-of", "json", "-show_streams", "-show_format", str(output)
            ]))
            streams = {stream["codec_type"]: stream for stream in data["streams"]}
            assert 2.9 <= float(data["format"]["duration"]) <= 3.2, data["format"]
            assert streams["audio"]["channels"] == (1 if channel == 0 else 2), streams
            formats = ("mp4", "flv", "mp3", "wav")
            assert output.suffix == f".{formats[kind]}"
            if kind in (0, 1):
                assert streams["video"]["height"] == height, streams
                if kind == 0 and not ranged:
                    checksum = run([
                        str(binary / "ffmpeg.exe"), "-v", "error", "-i", str(output),
                        "-map", "0:v:0", "-c:v", "rawvideo", "-f", "hash", "-hash", "sha256", "-",
                    ]).strip()
                    if video_checksum is None:
                        video_checksum = checksum
                    assert checksum == video_checksum, (checksum, video_checksum)
            else:
                assert "video" not in streams, streams
            assert not any(file.name.startswith(".jiudown-") for file in out.iterdir())
            segments = [path for method, path in server.requests if method == "GET" and urlsplit(path).path.endswith(".ts")]
            selected = 360 if kind in (2, 3) else height
            if ranged:
                assert len(server.ranges) == 4 and server.ranges[0][0] == 0, server.ranges
                assert all(a[1] + 1 == b[0] for a, b in zip(server.ranges, server.ranges[1:])), server.ranges
                assert not segments, segments
            else:
                assert len(segments) >= 3 and all(path.startswith(f"/{selected}/") for path in segments), segments
            samples.append([round(ms, 2), round(rss, 2), len(server.ranges) if ranged else len(segments)])
        results[f"{engine}_{'ranges' if ranged else formats[kind]}"] = {
            "median_ms": median(s[0] for s in samples),
            "median_peak_tree_rss_mib": median(s[1] for s in samples),
            "samples_ms_rss_mib_segments": samples,
        }
    (root / "video-with-audio-choice.m3u8").write_text(
        (root / "master.m3u8").read_text(encoding="utf-8") +
        f'#EXT-X-STREAM-INF:BANDWIDTH=96000,CODECS="mp4a.40.2"\nunused-audio.m3u8?{QUERY}\n', encoding="utf-8")
    with_audio_choice = dict(env, JIUDOWN_HLS_URL=f"{base}/video-with-audio-choice.m3u8?{QUERY}",
                             JIUDOWN_HLS_OUT=str(root / "standalone-unused"))
    server.requests.clear()
    _, _, text = measure([suite, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"],
                         env=with_audio_choice)
    target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in text.splitlines()
                       if line.startswith("JIUDOWN_OUTPUT ")))
    tracks = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_streams", "-of", "json", target]))
    assert {s["codec_type"] for s in tracks["streams"]} == {"video", "audio"}
    assert not any("unused-audio" in path for _, path in server.requests)
    results["standalone_audio_skipped_for_video"] = True
    server.wrong_range = True
    env["JIUDOWN_HLS_EXPECT_RANGE_ERROR"] = "1"
    env["JIUDOWN_HLS_OUT"] = str(root / "wrong-range")
    _, _, _ = measure([suite, "--exact", "core::hls::tests::media_fixture", "--ignored"], env=env)
    results["range_mismatch_rejected"] = True
    results["matching_decoded_video_sha256"] = video_checksum.decode("ascii")
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 21))
    args = parser.parse_args()
    binary = args.bin.resolve()
    suite = str(args.test_exe.resolve())
    with tempfile.TemporaryDirectory(prefix="jiudown-hls-") as directory:
        root = Path(directory)
        generate(str(binary / "ffmpeg.exe"), root)
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=root)) as server:
            server.requests = []
            server.ranges = []
            server.wrong_range = False
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                print(json.dumps(verify(root, server, binary, suite, args), indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
