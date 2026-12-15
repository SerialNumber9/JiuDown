"""Exercise native DASH routing, signed URLs, track selection, and local muxing."""

import argparse
import json
import os
import re
import tempfile
import threading
import xml.etree.ElementTree as ET
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import parse_qs, urlsplit

from measure_discovery import measure
from verify_hls import QUERY, SIGNED_VALUE, run

NS = "urn:mpeg:dash:schema:mpd:2011"


class Fixture(SimpleHTTPRequestHandler):
    extensions_map = {**SimpleHTTPRequestHandler.extensions_map, ".mpd": "application/dash+xml"}

    def do_GET(self):
        self.serve(super().do_GET)

    def do_HEAD(self):
        self.serve(super().do_HEAD)

    def serve(self, send_file):
        parts = urlsplit(self.path)
        self.server.requests.append((self.command, parts.path))
        if (parse_qs(parts.query) != {"token": [SIGNED_VALUE]}
                or self.headers.get("Referer") != self.server.referer):
            self.send_error(403)
            return
        if parts.path == "/signed":
            self.send_response(302)
            self.send_header("Location", f"/timeline/playlist.mpd?{QUERY}")
            self.end_headers()
            return
        if parts.path.startswith(("/ranges/", "/indexed/")) and not parts.path.endswith(".mpd"):
            file = Path(self.translate_path(parts.path))
            interval = re.fullmatch(r"bytes=(\d+)-(\d+)", self.headers.get("Range", ""))
            if not interval:
                if parts.path.startswith("/indexed/"):
                    send_file()
                else:
                    self.send_error(416)
                return
            data = file.read_bytes()
            start, end = map(int, interval.groups())
            if not 0 <= start <= end < len(data):
                self.send_error(416)
                return
            self.server.ranges.append((parts.path, start, end))
            etag = f'"{file.name}-1"'
            condition = self.headers.get("If-Match")
            self.server.conditions.append(condition)
            if condition and (condition != etag or self.server.problem == "precondition"):
                self.send_error(412)
                return
            if condition and self.server.problem == "etag":
                etag = f'"{file.name}-2"'
            problem = self.server.problem
            if problem == "unsupported" or (problem == "fragment" and condition):
                offset, size = index_box(data)
                if problem == "unsupported" and start == offset:
                    data = data[:offset + 4] + b"test" + data[offset + 8:]
                if problem == "fragment" and start >= offset + size:
                    version = data[offset + 8]
                    first_offset_start = offset + (28 if version else 24)
                    first_reference = offset + (40 if version else 32)
                    first_offset = int.from_bytes(data[first_offset_start:first_reference - 4], "big")
                    first_size = int.from_bytes(data[first_reference:first_reference + 4], "big")
                    second_fragment = offset + size + first_offset + first_size
                    assert start < second_fragment < end, (start, second_fragment, end)
                    data = data[:second_fragment + 4] + b"test" + data[second_fragment + 8:]
            self.send_response(206)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("ETag", etag)
            self.send_header("Content-Range", f"bytes {start + (self.server.problem == 'range')}-{end}/{len(data)}")
            self.send_header("Content-Length", str(end + 1 - start))
            self.end_headers()
            if self.command == "GET":
                self.wfile.write(data[start:end + 1])
            return
        send_file()

    def log_message(self, *_):
        pass


def generate(ffmpeg, root):
    ET.register_namespace("", NS)
    for label, addressing in (
        ("timeline", ["-use_template", "1", "-use_timeline", "1",
                      "-media_seg_name", "track-$RepresentationID$-$Time$.m4s"]),
        ("duration", ["-use_template", "1", "-use_timeline", "0",
                      "-media_seg_name", "track-$RepresentationID$-$Number%05d$.m4s"]),
        ("ranges", ["-single_file", "1", "-use_template", "0", "-use_timeline", "0"]),
        ("indexed", ["-single_file", "1", "-global_sidx", "1", "-use_template", "0", "-use_timeline", "0"]),
    ):
        folder = root / label
        folder.mkdir()
        mpd = folder / "playlist.mpd"
        run([
            ffmpeg, "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=24",
            "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", "3",
            "-map", "0:v", "-map", "0:v", "-map", "1:a",
            "-c:v", "libx264", "-preset", "ultrafast", "-g", "24", "-sc_threshold", "0",
            "-s:v:1", "320x180", "-b:v:0", "900k", "-b:v:1", "450k",
            "-c:a", "aac", "-ac", "2", "-seg_duration", "1",
            "-adaptation_sets", "id=0,streams=v id=1,streams=a", *addressing, "-f", "dash", mpd.name,
        ], cwd=folder)
        # The muxer names the first AAC fragment with its priming timestamp,
        # while the generated DASH timeline advertises its presentation start.
        primed = folder / "track-2--1024.m4s"
        if label == "timeline" and primed.is_file():
            primed.rename(folder / "track-2-0.m4s")
        tree = ET.parse(mpd)
        if label == "indexed":
            declare_indexes(folder, tree)
        for element in tree.iter():
            if element.tag == f"{{{NS}}}BaseURL" and element.text:
                element.text += f"?{QUERY}"
            for key in ("initialization", "media", "sourceURL"):
                if element.get(key):
                    element.set(key, f"{element.get(key)}?{QUERY}")
        tree.write(mpd, encoding="utf-8", xml_declaration=True)


def declare_indexes(folder, tree):
    for representation in tree.findall(f".//{{{NS}}}Representation"):
        # FFmpeg can write the global SIDX while still emitting SegmentList XML.
        if representation.find(f"{{{NS}}}SegmentBase") is not None:
            continue
        address = representation.find(f"{{{NS}}}BaseURL").text
        data = (folder / address).read_bytes()
        offset, size = index_box(data)
        representation.remove(representation.find(f"{{{NS}}}SegmentList"))
        index = ET.SubElement(representation, f"{{{NS}}}SegmentBase", indexRange=f"{offset}-{offset + size - 1}")
        if representation.get("mimeType") == "audio/mp4":
            ET.SubElement(index, f"{{{NS}}}Initialization", range=f"0-{offset - 1}")


def index_box(data):
    offset = 0
    while data[offset + 4:offset + 8] != b"sidx":
        size = int.from_bytes(data[offset:offset + 4], "big")
        assert size >= 8 and offset + size < len(data)
        offset += size
    size = int.from_bytes(data[offset:offset + 4], "big")
    assert size >= 32 and offset > 0 and offset + size < len(data)
    return offset, size


def verify(server, binaries, suite, root, samples):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = base + "/watch"
    output = {}
    decoded = {}
    valid_ranges = {}
    for engine, mode, format_index, problem, failure in (
        ("native", "timeline", 0, "", ""), ("ytdlp", "timeline", 0, "", ""),
        ("native", "duration", 3, "", ""), ("native", "ranges", 0, "", ""),
        ("native", "ranges", 0, "range", "字节范围不匹配"),
        ("native", "indexed", 0, "", ""), ("ytdlp", "indexed", 0, "", ""),
        ("native", "indexed", 3, "", ""),
        ("native", "indexed", 0, "precondition", "索引对应的轨道已更新"),
        ("native", "indexed", 0, "etag", "ETag 已更新"),
        ("native", "indexed", 0, "fragment", "分片容器与清单不符"),
        ("fallback", "indexed", 0, "unsupported", ""),
    ):
        timings = []
        key = f"{engine}_{mode}_{format_index}" + (f"_{problem}" if failure else "")
        for index in range(samples if mode in {"timeline", "indexed"} and not problem and format_index == 0 else 1):
            server.requests.clear()
            server.ranges.clear()
            server.conditions.clear()
            server.problem = problem
            destination = root / f"{key}-{index}"
            route = "/signed" if engine == "native" and mode == "timeline" else f"/{mode}/playlist.mpd"
            env = dict(os.environ, JIUDOWN_DASH_URL=f"{base}{route}?{QUERY}",
                       JIUDOWN_DASH_REFERER=server.referer, JIUDOWN_DASH_OUT=str(destination),
                       JIUDOWN_DASH_FFMPEG=str(binaries / "ffmpeg.exe"),
                       JIUDOWN_DASH_YTDLP=str(binaries / "yt-dlp.exe"),
                       JIUDOWN_DASH_ENGINE=engine, JIUDOWN_DASH_FORMAT=str(format_index))
            if failure:
                env["JIUDOWN_DASH_EXPECT_ERROR"] = failure
            elapsed, rss, stdout = measure(
                [suite, "--exact", "core::dash::tests::media_fixture", "--ignored", "--nocapture"], env=env,
            )
            if failure:
                expected_ranges = {"range": 1, "precondition": 3, "etag": 3, "fragment": 4}
                # The first track can have several concurrent requests in flight at cancellation.
                minimum = expected_ranges[problem]
                assert set(server.ranges) <= valid_ranges[mode], server.ranges
                if problem == "range":
                    assert len({path for path, _, _ in server.ranges}) == 1, server.ranges
                else:
                    assert server.conditions.count(None) == 2, server.conditions
                maximum = 4
                assert minimum <= len(server.ranges) <= maximum, server.ranges
                assert len(set(server.ranges)) == len(server.ranges), server.ranges
                assert not any(destination.glob("*.mp4")), destination
                continue
            target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                               if line.startswith("JIUDOWN_OUTPUT ")))
            metadata = json.loads(run([binaries / "ffprobe.exe", "-v", "error", "-show_format",
                                       "-show_streams", "-of", "json", target]))
            tracks = {track["codec_type"]: track for track in metadata["streams"]}
            assert tracks.get("audio", {}).get("channels") == (1 if format_index == 3 else 2), metadata
            assert 2.9 <= float(metadata["format"]["duration"]) <= 3.2, metadata
            fragments = [Path(path).name for method, path in server.requests
                         if method == "GET" and Path(path).name.startswith("track-")]
            if format_index == 3:
                assert set(tracks) == {"audio"} and tracks["audio"]["codec_name"] == "pcm_s16le", metadata
                if mode == "duration":
                    assert fragments and all("track-2-" in path for path in fragments), fragments
            else:
                assert tracks.get("video", {}).get("height") == 180, metadata
                decoded[engine, mode] = run([binaries / "ffmpeg.exe", "-v", "error", "-i", target,
                                            "-map", "0:v:0", "-f", "hash", "-"]).decode().strip()
            if engine == "native" and mode == "timeline":
                assert any(method == "HEAD" and path == "/signed" for method, path in server.requests)
                assert {path.split("-")[1] for path in fragments} == {"1", "2"}, fragments
            if engine == "native" and format_index == 0:
                valid_ranges[mode] = set(server.ranges)
            if mode == "ranges":
                assert len({path for path, _, _ in server.ranges}) == 2 and len(server.ranges) >= 8
            if mode == "indexed" and engine == "native":
                expected_ids = {"2"} if format_index == 3 else {"1", "2"}
                assert {Path(path).stem[-1] for path, _, _ in server.ranges} == expected_ids, server.ranges
                assert len(server.ranges) == 3 * len(expected_ids), server.ranges
                assert sum(condition is not None for condition in server.conditions) == 2 * len(expected_ids)
            if engine == "fallback":
                assert len(server.ranges) == 1 and server.conditions == [None], server.ranges
            assert list(destination.iterdir()) == [target]
            timings.append((elapsed, rss))
        if timings:
            output[key] = {"median_ms": round(median(item[0] for item in timings), 2),
                           "median_peak_tree_rss_mib": round(median(item[1] for item in timings), 2)}
    assert decoded["native", "timeline"] == decoded["ytdlp", "timeline"]
    assert decoded["native", "indexed"] == decoded["ytdlp", "indexed"] == decoded["ytdlp", "timeline"]
    assert decoded["fallback", "indexed"] == decoded["native", "indexed"]
    output["matching_decoded_video_sha256"] = decoded["native", "timeline"]
    output["wrong_range_rejected"] = True
    output["changed_indexed_track_rejected"] = True
    output["invalid_middle_fragment_rejected"] = True
    output["fallback_preserved_quality"] = True
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binaries = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-dash-") as directory:
        root = Path(directory)
        generate(binaries / "ffmpeg.exe", root)
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=root)) as server:
            server.requests = []
            server.ranges = []
            server.conditions = []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                print(json.dumps(verify(server, binaries, args.test_exe.resolve(), root, args.samples), indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
