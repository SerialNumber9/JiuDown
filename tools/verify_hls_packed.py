"""Exercise timestamped HLS audio through JiuDown's resolver and downloader."""

import argparse
import hashlib
import json
import math
import os
import shutil
import tempfile
import threading
from fractions import Fraction
from functools import partial
from http.server import ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import urlsplit

from measure_discovery import measure
from verify_hls import Fixture, QUERY, run
from verify_hls_aes import KEY, encrypt, key_tag
from verify_portable_runtime import assert_extracted, cold_launch


def tag(pts, version):
    payload = b"com.apple.streaming.transportStreamTimestamp\0" + pts.to_bytes(8, "big")
    frame = b"PRIV" + len(payload).to_bytes(4, "big") + b"\0\0" + payload
    assert len(frame) < 128
    return b"ID3" + bytes([version, 0, 0, 0, 0, 0, len(frame)]) + frame


def generate(root, binary, codec, rate, name=None):
    name = name or codec
    directory = root / name
    directory.mkdir()
    reference = directory / f"original.{codec}"
    encoder = {"mp3": "libmp3lame"}.get(codec, codec)
    options = ["-id3v2_version", "0", "-write_xing", "0"] if codec == "mp3" else []
    bitrate = ["-q:a", "4"] if name == "variable" else ["-b:a", "128k"]
    run([binary / "ffmpeg.exe", "-v", "error", "-f", "lavfi", "-i",
         f"sine=frequency=733:sample_rate={rate}", "-t", "3", "-ac", "2",
         "-c:a", encoder, *bitrate, *options, reference])
    source = reference.read_bytes()
    info = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-f", codec, "-show_frames",
                           "-show_entries", "stream=sample_rate:frame=nb_samples,pkt_pos,pkt_size",
                           "-of", "json", reference]))
    clock = int(info["streams"][0]["sample_rate"])
    frames = info["frames"]
    assert int(frames[0]["pkt_pos"]) == 0
    duration = Fraction(0)
    offset = 0
    lines = ["#EXTM3U", "#EXT-X-TARGETDURATION:2", "#EXT-X-MEDIA-SEQUENCE:0"]
    if name.startswith("encrypted"):
        (directory / "key.bin").write_bytes(KEY)
        lines.append(key_tag("key.bin"))
    for number in range(3):
        group = frames[len(frames) * number // 3:len(frames) * (number + 1) // 3]
        assert int(group[0]["pkt_pos"]) == offset
        end = int(group[-1]["pkt_pos"]) + int(group[-1]["pkt_size"])
        # Start half a second before rollover to exercise the 33-bit clock.
        pts = ((1 << 33) - 45_000 + round(duration * 90_000)) % (1 << 33)
        if name in {"gap", "encrypted-gap"} and number == 1:
            pts += 9_000
        if name == "bad-clock" and number == 2:
            pts += 1 << 33
        data = tag(pts, 3 + number % 2) + source[offset:end]
        if name.startswith("encrypted"):
            data = encrypt(data, KEY, number.to_bytes(16, "big"))
        if name == "truncated" and number == 2:
            data = data[:-3]
        leaf = f"{number}.{codec}"
        (directory / leaf).write_bytes(data)
        length = Fraction(sum(frame["nb_samples"] for frame in group), clock)
        lines.extend([f"#EXTINF:{float(length):.8f},", f"{leaf}?{QUERY}"])
        duration += length
        offset = end
    assert offset == len(source)
    lines.append("#EXT-X-ENDLIST")
    (directory / "index.m3u8").write_text("\n".join(lines) + "\n", encoding="utf-8")
    return reference


def long_fixture(root, binary):
    reference = root / "mp3/original.mp3"
    frames = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_frames",
                             "-show_entries", "frame=nb_samples:stream=sample_rate", "-of", "json", reference]))
    sample_count = sum(frame["nb_samples"] for frame in frames["frames"])
    rate = int(frames["streams"][0]["sample_rate"])
    duration = Fraction(sample_count, rate)
    copies = math.ceil(60 / duration)
    segment_duration = duration * copies
    block = reference.read_bytes() * copies
    digest = hashlib.sha256()
    directory = root / "long"
    directory.mkdir()
    lines = ["#EXTM3U", f"#EXT-X-TARGETDURATION:{math.ceil(segment_duration)}"]
    for index in range(30):
        leaf = f"{index}.mp3"
        (directory / leaf).write_bytes(tag(round(segment_duration * index * 90_000), 4) + block)
        lines.extend([f"#EXTINF:{float(segment_duration):.8f},", f"{leaf}?{QUERY}"])
        digest.update(block)
    (directory / "index.m3u8").write_text("\n".join([*lines, "#EXT-X-ENDLIST", ""]), encoding="utf-8")
    return digest.digest(), float(segment_duration * 30)


def verify(root, binary, suite, server, samples):
    origin = f"http://127.0.0.1:{server.server_port}"
    server.referer = origin + "/page"
    command = [suite, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"]
    results = {}

    def download(name, kind, channel=1, engine="native", missing_tools=False, error=None, index=0):
        server.requests.clear()
        out = root / f"output-{name}-{kind}-{channel}-{engine}-{index}"
        env = dict(os.environ, JIUDOWN_HLS_ENGINE=engine, JIUDOWN_HLS_REFERER=server.referer,
                   JIUDOWN_HLS_URL=f"{origin}/{name}/index.m3u8?{QUERY}",
                   JIUDOWN_HLS_HEIGHT="180" if name in {"independent", "standalone"} else "0",
                   JIUDOWN_HLS_FORMAT=str(kind), JIUDOWN_HLS_CHANNEL=str(channel), JIUDOWN_HLS_OUT=str(out),
                   JIUDOWN_HLS_FFMPEG=str(binary / ("absent.exe" if missing_tools else "ffmpeg.exe")),
                   JIUDOWN_HLS_YTDLP=str(binary / "yt-dlp.exe"))
        if error:
            env["JIUDOWN_HLS_EXPECT_ERROR"] = error
        try:
            elapsed, rss, stdout = measure(command, env=env)
        except RuntimeError as failure:
            raise RuntimeError(f"{name}/{kind}/{engine}: {failure}") from failure
        if error:
            assert not list(out.iterdir())
            return
        path = Path(next(line.removeprefix("JIUDOWN_OUTPUT ") for line in stdout.splitlines()
                         if line.startswith("JIUDOWN_OUTPUT ")))
        assert list(out.iterdir()) == [path], out
        assert path.suffix == "." + ["mp4", "flv", "mp3", "wav"][kind], path
        if engine == "native":
            requested = [urlsplit(url).path for method, url in server.requests if method == "GET"]
            media = [url for url in requested if not url.endswith((".m3u8", ".bin"))]
            assert len(media) == len(set(media)) == (30 if name == "long" else 3), requested
            prefixes = (f"/{name}/index.m3u8", "/aac/") if name in {"independent", "standalone"} else (f"/{name}/",)
            assert all(url.startswith(prefixes) for url in requested), requested
            assert requested.count("/encrypted/key.bin") == int(name == "encrypted")
        return path, elapsed, rss

    def decode(path, channels):
        return run([binary / "ffmpeg.exe", "-v", "error", "-i", path, "-map", "0:a:0", "-ac", str(channels),
                    "-c:a", "pcm_s16le", "-f", "hash", "-hash", "sha256", "-"])

    def packet_hashes(path):
        info = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_packets", "-show_data_hash", "sha256",
                               "-show_entries", "packet=data_hash", "-of", "json", path]))
        return [packet["data_hash"] for packet in info["packets"]]

    for codec, rate in [("aac", 44100), ("mp3", 44100), ("ac3", 44100), ("eac3", 48000)]:
        reference = generate(root, binary, codec, rate)
        wav, _, _ = download(codec, 3, channel=0)
        assert decode(wav, 1) == decode(reference, 1), codec
        assert json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_entries", "stream=channels",
                               "-of", "json", wav]))["streams"] == [{"channels": 1}]
        if codec == "aac":
            mp4, _, _ = download(codec, 0)
            assert decode(mp4, 2) == decode(reference, 2), codec
        if codec == "mp3":
            mono, _, _ = download(codec, 2, channel=0)
            streams = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_entries", "stream=channels",
                                      "-of", "json", mono]))["streams"]
            assert streams == [{"channels": 1}], streams
            timings = {"native": [], "ytdlp": []}
            for index in range(samples):
                engines = ("native", "ytdlp") if index % 2 == 0 else ("ytdlp", "native")
                for engine in engines:
                    result, ms, rss = download(codec, 2, engine=engine, missing_tools=engine == "native", index=index)
                    if engine == "native":
                        assert result.read_bytes() == reference.read_bytes()
                    else:
                        info = json.loads(run([binary / "ffprobe.exe", "-v", "error", "-show_streams",
                                               "-show_format", "-of", "json", result]))
                        assert info["streams"][0]["channels"] == 2 and 2.9 < float(info["format"]["duration"]) < 3.2
                        if index == 0:
                            results["compat_mp3_pcm_matches_reference"] = decode(result, 2) == decode(reference, 2)
                            original, exported = packet_hashes(reference), packet_hashes(result)
                            results["compat_mp3_packets"] = {
                                "reference_count": len(original), "export_count": len(exported),
                                "match": original == exported,
                            }
                    timings[engine].append([round(ms, 2), round(rss, 2)])
            results["mp3"] = {engine: {"median_ms": median(t[0] for t in values),
                                       "median_mib": median(t[1] for t in values), "samples": values}
                              for engine, values in timings.items()}
    ref = generate(root, binary, "mp3", 24000, "encrypted")
    result, _, _ = download("encrypted", 2, missing_tools=True)
    assert result.read_bytes() == ref.read_bytes()
    ref = generate(root, binary, "mp3", 44100, "variable")
    result, _, _ = download("variable", 2)
    assert packet_hashes(ref) == packet_hashes(result)
    folder = root / "independent"
    folder.mkdir()
    (folder / "index.m3u8").write_text(
        '#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Main",DEFAULT=YES,'
        f'URI="../aac/index.m3u8?{QUERY}"\n'
        '#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=320x180,AUDIO="a"\n'
        f'never-request-video.m3u8?{QUERY}\n', encoding="utf-8")
    result, _, _ = download("independent", 3)
    assert decode(result, 2) == decode(root / "aac/original.aac", 2)
    folder = root / "standalone"
    folder.mkdir()
    (folder / "index.m3u8").write_text(
        '#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=600000,RESOLUTION=320x180,CODECS="avc1.42c00d,mp4a.40.2"\n'
        f'never-request-video.m3u8?{QUERY}\n'
        '#EXT-X-STREAM-INF:BANDWIDTH=32000,CODECS="mp4a.40.2"\nnever-request-lower.m3u8\n'
        f'#EXT-X-STREAM-INF:BANDWIDTH=128000,CODECS="mp4a.40.2"\n../aac/index.m3u8?{QUERY}\n', encoding="utf-8")
    result, _, _ = download("standalone", 3)
    assert decode(result, 2) == decode(root / "aac/original.aac", 2)
    for name, reason in [("gap", "时间戳不连续"), ("encrypted-gap", "兼容媒体组件"),
                         ("bad-clock", "超出 33 位"), ("truncated", "音频帧不完整")]:
        generate(root, binary, "aac", 48000, name)
        download(name, 3, error=reason)
    results["decoded_audio_matches"] = ["aac", "mp3", "ac3", "eac3"]
    results["encrypted_mp3_matches_bytes"] = True
    digest, duration = long_fixture(root, binary)
    output, elapsed, rss = download("long", 2, missing_tools=True)
    with output.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").digest() == digest
    results["long_mp3"] = {"duration_seconds": round(duration, 3), "bytes": output.stat().st_size,
                           "elapsed_ms": round(elapsed, 2), "peak_mib": round(rss, 2)}
    return results


def verify_portable(root, portable, suite, server):
    app_root = root / "portable"
    app_root.mkdir()
    launcher = app_root / "portable.exe"
    shutil.copyfile(portable, launcher)
    cold_launch(app_root, launcher)
    app = app_root / "data/app"
    test = app / "packed-test.exe"
    shutil.copyfile(suite, test)
    manifest = json.loads((app / "runtime.json").read_text(encoding="utf-8"))
    for kind, groups in [(2, set()), (3, {"ffmpeg"})]:
        output = app_root / f"output-{kind}"
        env = dict(os.environ, JIUDOWN_HLS_ENGINE="native", JIUDOWN_HLS_HEIGHT="0", JIUDOWN_HLS_CHANNEL="1",
                   JIUDOWN_HLS_FORMAT=str(kind), JIUDOWN_HLS_OUT=str(output), JIUDOWN_HLS_REFERER=server.referer,
                   JIUDOWN_HLS_URL=f"http://127.0.0.1:{server.server_port}/mp3/index.m3u8?{QUERY}",
                   JIUDOWN_HLS_FFMPEG=str(app_root / "bin/ffmpeg.exe"), JIUDOWN_HLS_YTDLP=str(app_root / "bin/yt-dlp.exe"))
        measure([test, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"], env=env)
        assert_extracted(app_root, manifest, groups)
        if kind == 2:
            assert (output / "HLS-fixture.mp3").read_bytes() == (root / "mp3/original.mp3").read_bytes()
        else:
            assert (output / "HLS-fixture.wav").read_bytes()[:4] == b"RIFF"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 21))
    parser.add_argument("--portable", type=Path, help="also verify on-demand tools in a fresh portable installation")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="jiudown-packed-") as temporary:
        root = Path(temporary)
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=root)) as server:
            server.requests = []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                results = verify(root, args.bin.resolve(), args.test_exe.resolve(), server, args.samples)
                if args.portable:
                    verify_portable(root, args.portable.resolve(), args.test_exe.resolve(), server)
                    results["portable_mp3_no_tools_and_wav_ffmpeg_only"] = True
                print(json.dumps(results, indent=2))
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
