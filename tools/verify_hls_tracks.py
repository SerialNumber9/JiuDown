"""Exercise HLS default audio renditions, timeline alignment, and local muxing."""

import argparse
import json
import os
import tempfile
import threading
from functools import partial
from http.server import ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import urlsplit

from measure_discovery import measure
from verify_hls import Fixture, QUERY, run


def generate(ffmpeg, root, container):
    folder = root / container
    suffix = "m4s" if container == "fmp4" else "ts"
    for track in ("180", "360", "default", "alternate"):
        directory = folder / track
        directory.mkdir(parents=True)
        if track.isdigit():
            height = int(track)
            options = ["-i", f"testsrc2=s={height * 16 // 9}x{height}:r=24", "-t", "3",
                       "-c:v", "libx264", "-preset", "ultrafast", "-g", "24", "-sc_threshold", "0"]
        else:
            frequency = 880 if track == "default" else 440
            options = ["-i", f"sine=frequency={frequency}:sample_rate=48000", "-t", "2.75",
                       "-c:a", "aac", "-ac", "2", "-output_ts_offset", "0.25"]
        run([ffmpeg, "-v", "error", "-f", "lavfi", *options, "-hls_time", "1",
             "-hls_list_size", "0", "-hls_segment_type", container, "-hls_segment_filename",
             f"%02d.{suffix}", "playlist.m3u8"], cwd=directory)
        playlist = directory / "playlist.m3u8"
        text = playlist.read_text(encoding="utf-8")
        text = text.replace('URI="init.mp4"', f'URI="init.mp4?{QUERY}"')
        text = "\n".join(f"{line}?{QUERY}" if line.endswith(f".{suffix}") else line
                         for line in text.splitlines()) + "\n"
        playlist.write_text(text, encoding="utf-8")
    default = ('#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio",NAME="Default",LANGUAGE="en",'
               f'DEFAULT=YES,AUTOSELECT=YES,URI="default/playlist.m3u8?{QUERY}"\n')
    alternate = ('#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio",NAME="Alternative",LANGUAGE="de",'
                 f'DEFAULT=NO,AUTOSELECT=YES,URI="alternate/playlist.m3u8?{QUERY}"\n')
    variants = (f'#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=320x180,CODECS="avc1.42c00d,mp4a.40.2",AUDIO="audio"\n'
                f"180/playlist.m3u8?{QUERY}\n"
                f'#EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=640x360,CODECS="avc1.42c01e,mp4a.40.2",AUDIO="audio"\n'
                f"360/playlist.m3u8?{QUERY}\n")
    audio_only = (f'#EXT-X-STREAM-INF:BANDWIDTH=128000,CODECS="mp4a.40.2",AUDIO="audio"\n'
                  f"default/playlist.m3u8?{QUERY}\n")
    (folder / "multi.m3u8").write_text("#EXTM3U\n" + alternate + default + variants + audio_only, encoding="utf-8")
    (folder / "benchmark.m3u8").write_text("#EXTM3U\n" + default + variants, encoding="utf-8")

    for name in ("180", "default"):
        directory = folder / name
        fragments = sorted(directory.glob(f"*.{suffix}"))
        if container == "fmp4":
            fragments.insert(0, directory / "init.mp4")
        # Reconstitute a single track locally to record the input PTS and decoded data.
        (folder / f"{name}-reference.{suffix}").write_bytes(b"".join(path.read_bytes() for path in fragments))


def streams(probe, path):
    result = json.loads(run([probe, "-v", "error", "-show_streams", "-of", "json", path]))
    return {stream["codec_type"]: stream for stream in result["streams"]}


def checksum(ffmpeg, output, stream):
    return run([ffmpeg, "-v", "error", "-i", output, "-map", stream, "-f", "hash", "-"]).decode().strip()


def verify(server, binaries, suite, root, samples):
    base = f"http://127.0.0.1:{server.server_port}"
    server.referer = base + "/watch"
    ffmpeg = binaries / "ffmpeg.exe"
    ffprobe = binaries / "ffprobe.exe"
    metrics = {}
    video_digests = {}
    for engine, container, playlist, format_index in (
        ("native", "fmp4", "benchmark", 0), ("ytdlp", "fmp4", "benchmark", 0),
        ("native", "fmp4", "multi", 3), ("native", "mpegts", "multi", 0),
    ):
        label = f"{engine}_{container}_{format_index}"
        rows = []
        suffix = "m4s" if container == "fmp4" else "ts"
        for index in range(samples if playlist == "benchmark" else 1):
            server.requests.clear()
            destination = root / f"{label}-{index}"
            env = dict(os.environ, JIUDOWN_HLS_URL=f"{base}/{container}/{playlist}.m3u8?{QUERY}",
                       JIUDOWN_HLS_REFERER=server.referer, JIUDOWN_HLS_OUT=str(destination),
                       JIUDOWN_HLS_FFMPEG=str(ffmpeg), JIUDOWN_HLS_YTDLP=str(binaries / "yt-dlp.exe"),
                       JIUDOWN_HLS_ENGINE=engine, JIUDOWN_HLS_HEIGHT="180", JIUDOWN_HLS_FORMAT=str(format_index),
                       JIUDOWN_HLS_CHANNEL="0" if format_index == 3 else "1")
            ms, rss, stdout = measure([suite, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"], env=env)
            target = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                               if line.startswith("JIUDOWN_OUTPUT ")))
            actual = streams(ffprobe, target)
            assert list(destination.iterdir()) == [target]
            paths = {urlsplit(path).path for _, path in server.requests}
            downloaded = {Path(path).parent.name for path in paths if path.endswith((f".{suffix}", "/init.mp4"))}
            if format_index == 3:
                assert set(actual) == {"audio"}
                assert actual["audio"]["channels"] == 1 and actual["audio"]["codec_name"] == "pcm_s16le"
                assert downloaded == {"default"} and f"/{container}/360/playlist.m3u8" not in paths, paths
                assert f"/{container}/180/playlist.m3u8" not in paths and not any("/alternate/" in path for path in paths), paths
            else:
                assert actual["video"]["height"] == 180 and actual["audio"]["channels"] == 2, actual
                assert downloaded == {"180", "default"}, paths
                video = root / container / f"180-reference.{suffix}"
                audio = root / container / f"default-reference.{suffix}"
                expected = float(streams(ffprobe, audio)["audio"]["start_time"]) - float(streams(ffprobe, video)["video"]["start_time"])
                measured = float(actual["audio"]["start_time"]) - float(actual["video"]["start_time"])
                if container == "mpegts":
                    assert abs(expected) > 0.15, expected
                if engine == "native":
                    assert abs(expected - measured) < 0.035, (container, expected, measured)
                    assert abs(min(float(track["start_time"]) for track in actual.values())) < 0.085, actual
                video_digests[engine, container] = checksum(ffmpeg, target, "0:v:0")
                assert video_digests[engine, container] == checksum(ffmpeg, video, "0:v:0")
            rows.append((ms, rss))
        metrics[label] = {"median_ms": round(median(item[0] for item in rows), 2),
                          "median_peak_tree_rss_mib": round(median(item[1] for item in rows), 2)}
    assert video_digests["native", "fmp4"] == video_digests["ytdlp", "fmp4"]
    return metrics | {"matching_decoded_video_sha256": video_digests["native", "fmp4"],
                      "selected_default_audio_only": True, "preserved_relative_timestamps": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binaries = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-hls-tracks-") as directory:
        root = Path(directory)
        for container in ("fmp4", "mpegts"):
            generate(binaries / "ffmpeg.exe", root, container)
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=root)) as server:
            server.requests = []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                print(json.dumps(verify(server, binaries, args.test_exe.resolve(), root, args.samples), indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
