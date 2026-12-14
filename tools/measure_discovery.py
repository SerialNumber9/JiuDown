"""Compare cold static discovery on one HTTP fixture. Requires psutil."""
import argparse
import importlib.util
import json
import os
import subprocess
import threading
import time
from http.server import ThreadingHTTPServer
from pathlib import Path
from statistics import median

import psutil


def measure(command, request=None, env=None):
    start = time.perf_counter()
    process = subprocess.Popen(
        command,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
    )
    if request is not None:
        process.stdin.write(json.dumps(request).encode("utf-8"))
    process.stdin.close()
    root = psutil.Process(process.pid)
    peak = 0
    while process.poll() is None:
        try:
            processes = [root, *root.children(recursive=True)]
        except psutil.NoSuchProcess:
            break
        current = 0
        for child in processes:
            try:
                current += child.memory_info().rss
            except psutil.NoSuchProcess:
                pass
        peak = max(peak, current)
        time.sleep(0.005)
    out, err = process.stdout.read(), process.stderr.read()
    if process.wait():
        raise RuntimeError(out.decode(errors="replace") + err.decode(errors="replace"))
    return (time.perf_counter() - start) * 1000, peak / (1024 * 1024), out.decode("utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", required=True, help="previous jiudown-scrape.exe")
    parser.add_argument("--native-test", required=True, help="release cargo test executable")
    parser.add_argument("--capture", type=Path, help="new worker to compare through the same Rust entry point")
    parser.add_argument("--fixture", choices=("redirect", "dense"), default="redirect")
    parser.add_argument("--samples", type=int, default=7)
    args = parser.parse_args()
    if not 2 <= args.samples <= 20:
        parser.error("--samples must be between 2 and 20")

    fixture_path = Path(__file__).parent / "scrape-worker" / "test_worker.py"
    fixture_spec = importlib.util.spec_from_file_location("fixture", fixture_path)
    fixture = importlib.util.module_from_spec(fixture_spec)
    fixture_spec.loader.exec_module(fixture)
    with ThreadingHTTPServer(("127.0.0.1", 0), fixture.Fixture) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        url = f"http://127.0.0.1:{server.server_port}/{args.fixture}"
        env = dict(os.environ, JIUDOWN_BENCH_URL=url)
        engines = ("legacy", "capture") if args.capture else ("scrapling", "native")
        rounds = {name: [] for name in engines}
        for key in ("DYNAMIC", "DOWNLOAD", "EXPECT_ERROR"):
            env.pop("JIUDOWN_CAPTURE_" + key, None)

        def capture(worker):
            return measure(
                [args.native_test, "--exact", "scrape::tests::packaged_worker_works_under_process_supervision",
                 "--ignored", "--nocapture"],
                env=dict(env, JIUDOWN_CAPTURE_URL=url, JIUDOWN_CAPTURE_WORKER=str(Path(worker).resolve())),
            )

        def manifest(raw):
            return json.loads(next(line.removeprefix("JIUDOWN_MANIFEST ") for line in raw.splitlines()
                                   if line.startswith("JIUDOWN_MANIFEST ")))

        try:
            for iteration in range(args.samples):
                if args.capture:
                    if iteration % 2:
                        new_time, new_peak, new_raw = capture(args.capture)
                        old_time, old_peak, old_raw = capture(args.baseline)
                    else:
                        old_time, old_peak, old_raw = capture(args.baseline)
                        new_time, new_peak, new_raw = capture(args.capture)
                    old = manifest(old_raw)
                else:
                    old_time, old_peak, old_raw = measure([args.baseline], {"url": url})
                    new_time, new_peak, new_raw = measure(
                        [args.native_test, "--exact", "static_page::tests::measure_native_discovery",
                         "--ignored", "--nocapture"], env=env
                    )
                    old = json.loads(old_raw)
                new = manifest(new_raw)
                assert old["title"] == new["title"]
                identity = lambda page: {(x["url"], x["kind"], x["referer"]) for x in page["resources"]}
                assert identity(old) == identity(new)
                rounds[engines[0]].append((old_time, old_peak))
                rounds[engines[1]].append((new_time, new_peak))
        finally:
            server.shutdown()
            thread.join()
    print(json.dumps({
        "samples_per_engine": args.samples,
        "resources_per_sample": len(new["resources"]),
        "sample_interval_ms": 5,
        "results": {
            name: {
                "median_ms": round(median(item[0] for item in samples), 1),
                "median_peak_tree_rss_mib": round(median(item[1] for item in samples), 1),
                "raw_ms_rss_mib": [[round(x, 1) for x in item] for item in samples],
            }
            for name, samples in rounds.items()
        },
    }, indent=2))


if __name__ == "__main__":
    main()
