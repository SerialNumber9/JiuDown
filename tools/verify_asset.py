"""Exercise direct HTTP transfers, restarts and validators with a local server."""

import argparse
import hashlib
import json
import os
import socket
import tempfile
import threading
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from measure_discovery import measure

MIB = 1024 * 1024
CHUNKS = {
    1: bytes(range(256)) * (MIB // 256),
    2: bytes(reversed(range(256))) * (MIB // 256),
}


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        parsed = urlsplit(self.path)
        case = parse_qs(parsed.query).get("case", [None])[0]
        if case not in self.server.cases or self.headers.get("Referer") != self.server.referer:
            self.send_error(403)
            return
        if self.headers.get("Accept-Encoding") != "identity":
            self.send_error(400)
            return
        state = self.server.cases[case]
        request_range = self.headers.get("Range")
        validator = self.headers.get("If-Range")
        events = state["requests"]
        events.append([parsed.path, request_range, validator])
        size = state["size"]
        version = 1
        first = 0
        last = size - 1
        status = 200
        tag = 'W/"fixture-1"' if case == "weak" else '"fixture-1"'
        limit = size
        if case == "redirect" and parsed.path == "/download":
            path = "origin-a" if len(events) == 1 else "origin-b"
            self.send_response(302)
            self.send_header("Location", f"/{path}?case={case}")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        count = sum(request[0] != "/download" for request in events) if case == "redirect" else len(events)
        if request_range and case in {"resume", "short", "range", "redirect"}:
            assert validator == '"fixture-1"', validator
            first = int(request_range.removeprefix("bytes=").removesuffix("-"))
            status = 206
            if case == "short":
                last = min(last, first + MIB - 1)
            if case == "range":
                first += 1
            if case == "redirect":
                version = 2
            limit = last - first + 1
        if case == "changed" and count > 1:
            version = 2
            tag = '"fixture-2"'
        if case == "redirect" and parsed.path == "/origin-b":
            version = 2
        if count == 1 and case not in {"whole", "locked"}:
            limit = state["break_at"]
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("Content-Disposition", "attachment; filename*=UTF-8''sample%20file.bin")
        self.send_header("ETag", tag)
        self.send_header("Content-Length", str(last - first + 1))
        if status == 206:
            self.send_header("Content-Range", f"bytes {first}-{last}/{size}")
        self.send_header("Connection", "close")
        self.end_headers()
        if case == "locked":
            self.server.ready.set()
            self.server.release.wait(15)
        try:
            self.write_payload(first, limit, version)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            pass
        if count == 1 and case not in {"whole", "locked"}:
            self.connection.shutdown(socket.SHUT_WR)

    def write_payload(self, offset, count, version):
        chunk = CHUNKS[version]
        while count:
            start = offset % len(chunk)
            portion = min(len(chunk) - start, count)
            self.wfile.write(memoryview(chunk)[start:start + portion])
            offset += portion
            count -= portion

    def log_message(self, *_):
        pass


def invoke(suite, server, root, case, expected=None):
    port = server.server_port
    output = root / case
    env = dict(os.environ, JIUDOWN_ASSET_URL=f"http://127.0.0.1:{port}/download?case={case}",
               JIUDOWN_ASSET_REFERER=server.referer, JIUDOWN_ASSET_OUT=str(output))
    if expected:
        env["JIUDOWN_ASSET_FAIL"] = expected
    try:
        elapsed, rss, stdout = measure(
            [suite, "--exact", "http_asset::tests::transfer_fixture", "--ignored", "--nocapture"], env=env,
        )
    except RuntimeError as error:
        raise RuntimeError(f"{case}: {error}") from error
    if expected:
        return elapsed, rss, None
    filename = next(line.removeprefix("JIUDOWN_ASSET ") for line in stdout.splitlines()
                    if line.startswith("JIUDOWN_ASSET "))
    return elapsed, rss, Path(filename)


def verify_file(output, size, version):
    assert output.name.endswith("-sample file.bin"), output
    assert output.stat().st_size == size
    digest = hashlib.sha256()
    chunk = CHUNKS[version]
    count, rest = divmod(size, len(chunk))
    for _ in range(count):
        digest.update(chunk)
    digest.update(chunk[:rest])
    with output.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").digest() == digest.digest()
    assert not list(output.parent.glob("*.part")) and not list(output.parent.glob("*.resume.json"))


def cases(server, suite, root, size):
    limit = size * 3 // 4
    server.cases = {
        name: {"requests": [], "size": size if name in {"whole", "resume"} else 4 * MIB,
               "break_at": limit if name == "resume" else MIB}
        for name in ("whole", "resume", "changed", "weak", "short", "range", "redirect", "locked")
    }
    server.referer = f"http://127.0.0.1:{server.server_port}/source"
    server.ready = threading.Event()
    server.release = threading.Event()
    samples = {}
    elapsed, rss, output = invoke(suite, server, root, "whole")
    verify_file(output, size, 1)
    samples["whole"] = {"elapsed_ms": round(elapsed, 2), "peak_rss_mib": round(rss, 2), "bytes": size}
    for name in ("resume", "changed", "weak", "short", "range", "redirect"):
        invoke(suite, server, root, name, expected="可重试")
        folder = root / name / "网页资源"
        partial = next(folder.glob("*.part"))
        offset = partial.stat().st_size
        state = server.cases[name]
        assert offset == state["break_at"], (name, offset, state)
        records = list(folder.glob("*.resume.json"))
        assert bool(records) == (name != "weak"), (name, records)
        if records:
            assert "http://" not in records[0].read_text(encoding="utf-8")
        elapsed, rss, output = invoke(suite, server, root, name)
        verify_file(output, state["size"], 2 if name in {"changed", "redirect"} else 1)
        ranges = [record[1] for record in state["requests"] if record[1]]
        expected = [] if name == "weak" else [f"bytes={offset}-"]
        if name == "short":
            expected += [f"bytes={index * MIB}-" for index in (2, 3)]
        if name == "redirect":
            expected *= 2  # Both the redirect and its destination received the conditional request.
        assert ranges == expected, (name, state)
        if name in {"range", "redirect"}:
            assert state["requests"][-1][1] is None, (name, state)
        if name == "resume":
            assert len(state["requests"]) == 2, state
            samples["resume"] = {"elapsed_ms": round(elapsed, 2), "peak_rss_mib": round(rss, 2),
                                 "bytes": state["size"] - offset, "retained_bytes": offset}

    with ThreadPoolExecutor(max_workers=1) as pool:
        first = pool.submit(invoke, suite, server, root, "locked")
        try:
            assert server.ready.wait(10)
            invoke(suite, server, root, "locked", expected="已有一个文件传输")
        finally:
            server.release.set()
        verify_file(first.result()[2], server.cases["locked"]["size"], 1)
        assert len(server.cases["locked"]["requests"]) == 1
    samples["checks"] = [*server.cases]
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-exe", type=Path, required=True)
    parser.add_argument("--mib", type=int, default=128, choices=(16, 32, 64, 128, 256, 512))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="jiudown-asset-") as folder:
        with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
            worker = threading.Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                result = cases(server, str(args.test_exe.resolve()), Path(folder), args.mib * MIB)
            finally:
                server.shutdown()
                worker.join()
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
