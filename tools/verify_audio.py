"""Verify bounded native audio probing, original bytes, and channel conversion."""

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
from urllib.parse import parse_qs, urlsplit

from measure_discovery import measure
from verify_hls import run
from verify_mp4 import QUERY, SIGNATURE


SAMPLES = {
    "mp3": ("libmp3lame", "audio/mpeg"),
    "wav": ("pcm_s16le", "audio/x-wav"),
    "flac": ("flac", "audio/flac"),
    "m4a": ("aac", "audio/mp4"),
    "aac": ("aac", "audio/aac"),
    "opus": ("libopus", "audio/opus"),
    "ogg": ("libvorbis", "audio/ogg"),
    "aiff": ("pcm_s16be", "audio/aiff"),
    "ac3": ("ac3", "audio/ac3"),
    "eac3": ("eac3", "audio/eac3"),
}


class Fixture(BaseHTTPRequestHandler):
    def do_HEAD(self):
        self.respond()

    def do_GET(self):
        self.respond()

    def respond(self):
        address = urlsplit(self.path)
        if (address.path != self.server.route or parse_qs(address.query) != {"signature": [SIGNATURE]}
                or self.headers.get("Referer") != self.server.referer):
            self.send_error(403)
            return
        requested = self.headers.get("Range")
        self.server.requests.append((self.command, requested))
        data = (self.server.replacement if self.server.replacement and not requested else self.server.data)
        start, end = 0, len(data) - 1
        status = 200
        if requested and not self.server.ignore_range:
            interval = re.fullmatch(r"bytes=(\d+)-(\d*)", requested)
            if not interval:
                self.send_error(416)
                return
            start = int(interval[1])
            end = min(end, int(interval[2])) if interval[2] else end
            if not 0 <= start <= end < len(data):
                self.send_error(416)
                return
            status = 206
        self.send_response(status)
        self.send_header("Content-Type", self.server.content_type)
        self.send_header("Content-Length", str(end - start + 1))
        if self.server.content_type != "application/octet-stream":
            self.send_header("Content-Disposition", f'attachment; filename="clip.{self.server.kind}"')
        self.send_header("ETag", '"audio-fixture"')
        if status == 206:
            self.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
        self.end_headers()
        if self.command == "GET":
            try:
                self.wfile.write(memoryview(data)[start:end + 1])
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
                pass

    def log_message(self, *_):
        pass


def generate(ffmpeg, root):
    for extension, (codec, _) in SAMPLES.items():
        run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000",
             "-t", "3", "-ac", "6" if extension in {"ac3", "eac3"} else "2", "-c:a", codec,
             "-metadata", "title=Native audio fixture", root / f"clip.{extension}"])
    run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000",
         "-t", "3", "-ac", "1", "-c:a", "libmp3lame", root / "mono.mp3"])


def verify(server, binary, suite, root, samples):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = base + "/source"
    outcomes = {}
    byte_verified = []
    for kind, fmt, channels, route, label, mode in (
        ("mp3", 2, 2, "/clip.mp3", "native_mp3_same", "fast"),
        ("mp3", 2, 2, "/clip.mp3", "ytdlp_mp3_same", "compat"),
        ("wav", 3, 2, "/signed", "native_wav_same", "fast"),
        ("flac", 4, 2, "/signed", "native_flac_original", "fast"),
        ("m4a", 4, 2, "/signed", "probe_m4a_original", "metadata"),
        ("aac", 4, 2, "/clip.aac", "probe_aac_original", "metadata"),
        ("aac", 4, 2, "/signed", "sniff_aac_original", "metadata"),
        ("opus", 4, 2, "/clip.opus", "probe_opus_original", "metadata"),
        ("ogg", 4, 2, "/clip.ogg", "probe_ogg_original", "metadata"),
        ("aiff", 4, 2, "/clip.aiff", "probe_aiff_original", "metadata"),
        ("ac3", 4, 6, "/clip.ac3", "native_ac3_original", "fast"),
        ("eac3", 4, 6, "/signed", "native_eac3_original", "fast"),
        ("ac3", 3, 1, "/clip.ac3", "native_ac3_wav", "convert"),
        ("eac3", 4, 6, "/signed", "replaced_eac3", "changed"),
        ("mp3", 2, 1, "/clip.mp3", "native_mp3_downmix", "convert"),
        ("flac", 3, 1, "/clip.flac", "native_flac_wav", "convert"),
        ("wav", 0, 2, "/clip.wav", "native_wav_mp4", "convert"),
        ("mp3", 2, 2, "/clip.mp3", "changed_mp3_channels", "changed"),
    ):
        server.data = (root / f"clip.{kind}").read_bytes()
        server.kind, server.content_type, server.route = kind, SAMPLES[kind][1], route
        if label in {"native_eac3_original", "sniff_aac_original"}:
            server.content_type = "application/octet-stream"
        server.replacement = (root / "mono.mp3").read_bytes() if mode == "changed" else None
        server.ignore_range = kind == "flac" and mode == "fast"
        rows = []
        for index in range(samples if label.endswith("mp3_same") else 1):
            server.requests.clear()
            folder = root / f"{label}-{index}"
            env = dict(os.environ, JIUDOWN_AUDIO_URL=f"{base}{route}?{QUERY}", JIUDOWN_AUDIO_REFERER=server.referer,
                       JIUDOWN_AUDIO_OUT=str(folder), JIUDOWN_AUDIO_FORMAT=str(fmt), JIUDOWN_AUDIO_KIND=kind,
                       JIUDOWN_AUDIO_CHANNEL=str(min(channels, 2) - 1),
                       JIUDOWN_AUDIO_SOURCE_CHANNELS="6" if kind in {"ac3", "eac3"} else "2",
                       JIUDOWN_AUDIO_FFMPEG=str(binary / "ffmpeg.exe" if mode in {"compat", "convert"} else root / "absent" / "ffmpeg.exe"))
            if mode == "compat":
                env["JIUDOWN_AUDIO_COMPAT"] = "1"
                env["JIUDOWN_AUDIO_YTDLP"] = str(binary / "yt-dlp.exe")
            else:
                env["JIUDOWN_AUDIO_YTDLP"] = str((binary if mode == "metadata" else root / "absent") / "unavailable.exe")
            if mode == "changed":
                env["JIUDOWN_AUDIO_CHANGED"] = "1"
            elapsed, rss, stdout = measure([suite, "--exact", "core::audio::tests::audio_fixture", "--ignored", "--nocapture"], env=env)
            if mode in {"fast", "convert", "changed"}:
                expected = [("HEAD", None)] if route == "/signed" else []
                assert server.requests == expected + [("GET", "bytes=0-16383"), ("HEAD", None), ("GET", None)], server.requests
            if mode == "changed":
                assert not list(folder.iterdir())
                continue
            target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                               if line.startswith("JIUDOWN_OUTPUT ")))
            assert target.suffix == "." + (kind if fmt == 4 else ("mp4", "flv", "mp3", "wav")[fmt])
            metadata = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_streams",
                                       "-show_format", "-of", "json", target]))
            assert len(metadata["streams"]) == 1 and metadata["streams"][0]["channels"] == channels, metadata
            if fmt != 4:
                expected_codec = ("aac", "aac", "mp3", "pcm_s16le")[fmt]
                assert metadata["streams"][0]["codec_name"] == expected_codec, metadata
            if kind != "aac":  # Raw ADTS duration is estimated from bitrate.
                assert 2.9 < float(metadata["format"]["duration"]) < 3.2, metadata
            if mode in {"fast", "metadata", "compat"}:
                assert hashlib.sha256(target.read_bytes()).digest() == hashlib.sha256(server.data).digest(), target
                assert list(folder.iterdir()) == [target]
            if mode == "convert":
                assert not list((folder / ".jiudown-media").iterdir())
            rows.append((elapsed, rss))
        if mode in {"fast", "metadata"}:
            byte_verified.append(kind)
        if rows:
            outcomes[label] = {"median_ms": round(median(row[0] for row in rows), 2),
                               "median_peak_tree_rss_mib": round(median(row[1] for row in rows), 2)}
    outcomes["original_bytes_verified"] = byte_verified
    outcomes["changed_channels_rejected"] = True
    return outcomes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binary = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-audio-") as temporary:
        root = Path(temporary)
        generate(binary / "ffmpeg.exe", root)
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            server.requests = []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                print(json.dumps(verify(server, binary, args.test_exe.resolve(), root, args.samples), indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
