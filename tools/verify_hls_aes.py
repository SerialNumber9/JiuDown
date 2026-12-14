"""Verify AES-128 HLS playback artifacts and the native/yt-dlp resource costs."""

import argparse
import json
import os
import re
import tempfile
import threading
from functools import partial
from http.server import ThreadingHTTPServer
from pathlib import Path
from statistics import median
from urllib.parse import urlsplit

from cryptography.hazmat.primitives import padding
from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes

from measure_discovery import measure
from verify_hls import Fixture, QUERY, generate, run


SEQUENCE = 36
KEY = bytes(range(16))
ROTATED = bytes(range(16, 32))
EXPLICIT = bytes(range(32, 48))


def encrypt(data, key, iv, *, invalid_padding=False):
    pad = padding.PKCS7(128).padder()
    padded = pad.update(data) + pad.finalize()
    if invalid_padding:
        padded = padded[:-1] + b"\0"
    encryptor = Cipher(algorithms.AES128(key), modes.CBC(iv)).encryptor()
    return encryptor.update(padded) + encryptor.finalize()


def key_tag(name, iv=None):
    tag = f'#EXT-X-KEY:METHOD=AES-128,URI="{name}?{QUERY}"'
    return f"{tag},IV=0x{iv.hex()}" if iv is not None else tag


def playlist(root, name, lines):
    directory = root / name
    master = ['#EXTM3U', '#EXT-X-STREAM-INF:BANDWIDTH=650000,RESOLUTION=320x180,CODECS="avc1.42c00d,mp4a.40.2"',
              f"{name}/playlist.m3u8?{QUERY}"]
    (root / f"{name}.m3u8").write_text("\n".join(master) + "\n", encoding="utf-8")
    (directory / "playlist.m3u8").write_text("\n".join([
        "#EXTM3U", "#EXT-X-VERSION:6", f"#EXT-X-MEDIA-SEQUENCE:{SEQUENCE}",
        "#EXT-X-TARGETDURATION:1", *lines, "#EXT-X-ENDLIST",
    ]) + "\n", encoding="utf-8")


def ts_fixture(root, name):
    directory = root / name
    directory.mkdir()
    (directory / "key.bin").write_bytes(KEY if name != "invalid-key" else KEY + b"\0")
    (directory / "rotated.bin").write_bytes(ROTATED)
    lines = [key_tag("key.bin")]
    for index, source in enumerate(sorted((root / "180").glob("*.ts"))):
        data = source.read_bytes()
        if index <= 1 and (name != "reset" or index == 0):
            data = encrypt(data, KEY, (SEQUENCE + index).to_bytes(16, "big"),
                           invalid_padding=name == "invalid-padding" and index == 1)
        elif name == "reset":
            if index == 1:
                lines.append("#EXT-X-KEY:METHOD=NONE")
        else:
            lines.append(key_tag("rotated.bin", EXPLICIT))
            data = encrypt(data, ROTATED, EXPLICIT)
        if name == "invalid-length" and index == 1:
            data = data[:-1]
        (directory / source.name).write_bytes(data)
        lines.extend(["#EXTINF:1.000,", f"{source.name}?{QUERY}"])
    playlist(root, name, lines)


def fmp4_fixture(root):
    directory = root / "encrypted-ranges"
    directory.mkdir()
    (directory / "map.bin").write_bytes(ROTATED)
    (directory / "key.bin").write_bytes(KEY)
    raw = (root / "ranges/shared.mp4").read_bytes()
    text = (root / "ranges/playlist.m3u8").read_text(encoding="utf-8")
    ranges = re.findall(r"BYTERANGE[=:]\"?(\d+)(?:@(\d+))?", text)
    assert len(ranges) == 4, ranges
    encrypted = bytearray()
    lines = [key_tag("map.bin", EXPLICIT)]
    previous_end = 0
    for index, (size, offset) in enumerate(ranges):
        start = int(offset) if offset else previous_end
        stop = start + int(size)
        iv = (SEQUENCE + index - 1).to_bytes(16, "big") if index else EXPLICIT
        ciphertext = encrypt(raw[start:stop], KEY if index else ROTATED, iv)
        offset = len(encrypted)
        encrypted.extend(ciphertext)
        if index == 0:
            lines += [f'#EXT-X-MAP:URI="shared.mp4?{QUERY}",BYTERANGE="{len(ciphertext)}@0"',
                      key_tag("key.bin")]
        else:
            interval = str(len(ciphertext)) if index == 2 else f"{len(ciphertext)}@{offset}"
            lines += ["#EXTINF:1.000,", f"#EXT-X-BYTERANGE:{interval}", f"shared.mp4?{QUERY}"]
        previous_end = stop
    (directory / "shared.mp4").write_bytes(encrypted)
    playlist(root, directory.name, lines)


def audio_fixture(ffmpeg, root):
    directory = root / "audio-track"
    directory.mkdir()
    run([ffmpeg, "-v", "error", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "3",
         "-c:a", "aac", "-ac", "2", "-hls_time", "1", "-hls_list_size", "0",
         "-hls_segment_filename", "%02d.ts", "clear.m3u8"], cwd=directory)
    lines = [key_tag("key.bin")]
    (directory / "key.bin").write_bytes(KEY)
    for index, source in enumerate(sorted(directory.glob("*.ts"))):
        source.write_bytes(encrypt(source.read_bytes(), KEY, (SEQUENCE + index).to_bytes(16, "big")))
        lines.extend(["#EXTINF:1.000,", f"{source.name}?{QUERY}"])
    playlist(root, directory.name, lines)
    (root / "audio-only.m3u8").write_text(
        '#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio",NAME="Default",DEFAULT=YES,AUTOSELECT=YES,'
        f'URI="audio-track/playlist.m3u8?{QUERY}"\n'
        '#EXT-X-STREAM-INF:BANDWIDTH=650000,RESOLUTION=320x180,AUDIO="audio"\n'
        f'rotation/playlist.m3u8?{QUERY}\n', encoding="utf-8")


def verify(root, server, binary, suite, count):
    origin = f"http://127.0.0.1:{server.server_port}"
    server.referer = origin + "/watch"
    server.requests = []
    server.ranges = []
    server.wrong_range = False
    command = [suite, "--exact", "core::hls::tests::media_fixture", "--ignored", "--nocapture"]
    probe = dict(os.environ, JIUDOWN_HLS_URL=f"{origin}/rotation/playlist.m3u8?{QUERY}",
                 JIUDOWN_HLS_REFERER=server.referer, JIUDOWN_HLS_OUT=str(root / "probe-unused"),
                 JIUDOWN_HLS_FFMPEG=str(binary / "ffmpeg.exe"), JIUDOWN_HLS_YTDLP=str(binary / "yt-dlp.exe"),
                 JIUDOWN_HLS_ENGINE="native", JIUDOWN_HLS_FORMAT="0", JIUDOWN_HLS_PROBE_ONLY="1")
    _, _, labels = measure(command, env=probe)
    assert "原始码流" in labels
    assert server.requests == [("GET", f"/rotation/playlist.m3u8?{QUERY}")], server.requests
    outcomes = {}
    clear = None
    for name, engine, rounds, error in (
        ("master", "native", 1, None),
        ("rotation", "native", count, None),
        ("rotation", "ytdlp", count, None),
        ("reset", "native", 1, None),
        ("encrypted-ranges", "native", 1, None),
        ("audio-only", "native", 1, None),
        ("invalid-key", "native", 1, "密钥长度"),
        ("invalid-length", "native", 1, "密文长度无效"),
        ("invalid-padding", "native", 1, "填充校验失败"),
    ):
        rows = []
        for index in range(rounds):
            server.requests.clear()
            server.ranges.clear()
            out = root / f"output-{name}-{engine}-{index}"
            env = dict(os.environ, JIUDOWN_HLS_URL=f"{origin}/{name}.m3u8?{QUERY}",
                       JIUDOWN_HLS_REFERER=server.referer, JIUDOWN_HLS_OUT=str(out),
                       JIUDOWN_HLS_FFMPEG=str(binary / "ffmpeg.exe"), JIUDOWN_HLS_YTDLP=str(binary / "yt-dlp.exe"),
                       JIUDOWN_HLS_ENGINE=engine, JIUDOWN_HLS_HEIGHT="180",
                       JIUDOWN_HLS_FORMAT="3" if name == "audio-only" else "0",
                       JIUDOWN_HLS_CHANNEL="1")
            if error:
                env["JIUDOWN_HLS_EXPECT_ERROR"] = error
            try:
                elapsed, rss, text = measure(command, env=env)
            except RuntimeError as failure:
                raise RuntimeError(f"{name}/{engine}: {failure}") from failure
            requests = [urlsplit(address).path for method, address in server.requests if method == "GET"]
            if engine == "native" and name not in {"master", "encrypted-ranges", "audio-only"}:
                expected = [f"/{name}/key.bin"]
                if name == "rotation":
                    expected.append(f"/{name}/rotated.bin")
                assert [request for request in requests if request.endswith(".bin")] == expected, requests
            if name == "encrypted-ranges":
                assert len(server.ranges) == 4, server.ranges
                assert all(first[1] + 1 == second[0] for first, second in zip(server.ranges, server.ranges[1:]))
                assert [r for r in requests if r.endswith(".bin")] == [
                    "/encrypted-ranges/map.bin", "/encrypted-ranges/key.bin",
                ], requests
            if not error:
                result = next(line.removeprefix("JIUDOWN_OUTPUT ") for line in text.splitlines()
                              if line.startswith("JIUDOWN_OUTPUT "))
                assert not any(file.name.startswith(".jiudown-") for file in out.iterdir())
                if name == "audio-only":
                    streams = json.loads(run([str(binary / "ffprobe.exe"), "-v", "error",
                                              "-show_streams", "-of", "json", result]))["streams"]
                    assert [(s["codec_type"], s["codec_name"], s["channels"]) for s in streams] == [
                        ("audio", "pcm_s16le", 2),
                    ]
                    assert all(r == "/audio-only.m3u8" or r.startswith("/audio-track/") for r in requests)
                    assert requests.count("/audio-track/key.bin") == 1
                else:
                    hashes = tuple(run([str(binary / "ffmpeg.exe"), "-v", "error", "-i", result,
                                        "-map", selection, "-f", "hash", "-hash", "sha256", "-"]).strip()
                                   for selection in ("0:v:0", "0:a:0"))
                    if clear is None:
                        clear = hashes
                    if name != "encrypted-ranges":
                        assert hashes == clear, (name, hashes, clear)
                    else:
                        source = root / "ranges/shared.mp4"
                        expected = run([str(binary / "ffmpeg.exe"), "-v", "error", "-i", source,
                                        "-map", "0:v:0", "-f", "hash", "-hash", "sha256", "-"]).strip()
                        assert hashes[0] == expected, hashes
            rows.append((elapsed, rss))
        outcomes[f"{name}_{engine}"] = {"median_ms": round(median(row[0] for row in rows), 2),
                                        "median_peak_tree_rss_mib": round(median(row[1] for row in rows), 2)}
    return outcomes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin", type=Path, required=True)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=5, choices=range(1, 11))
    args = parser.parse_args()
    binary = args.bin.resolve()
    with tempfile.TemporaryDirectory(prefix="jiudown-hls-aes-") as temporary:
        root = Path(temporary)
        generate(str(binary / "ffmpeg.exe"), root)
        for name in ("rotation", "reset", "invalid-key", "invalid-length", "invalid-padding"):
            ts_fixture(root, name)
        fmp4_fixture(root)
        audio_fixture(str(binary / "ffmpeg.exe"), root)
        with ThreadingHTTPServer(("127.0.0.1", 0), partial(Fixture, directory=root)) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                result = verify(root, server, binary, str(args.test_exe.resolve()), args.samples)
            finally:
                server.shutdown()
                thread.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
