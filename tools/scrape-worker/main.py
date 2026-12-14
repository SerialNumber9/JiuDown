import json
import logging
import os
import sys
from pathlib import Path
from urllib.parse import urlsplit

from scrapling.fetchers import Fetcher, StealthyFetcher

MAX_PAGE_BYTES = 4 * 1024 * 1024
MAX_EVENTS = 1000
MAX_EVENT_BYTES = 1024 * 1024
TRANSPORT_TYPES = {"script", "stylesheet", "eventsource", "ping", "websocket", "preflight"}


class NetworkCapture:
    def __init__(self):
        self.responses = {}
        self.used = 0
        self.truncated = False

    def observe(self, response):
        address = response.url
        if not 200 <= response.status < 300 or len(address) > 16384 or address in self.responses:
            return
        headers = response.headers
        mime = headers.get("content-type", "")[:256]
        attachment = headers.get("content-disposition", "").split(";", 1)[0].strip().lower() == "attachment"
        if not attachment and response.request.resource_type in TRANSPORT_TYPES:
            return
        try:
            referer = response.frame.url
            if len(referer) > 16384:
                referer = ""
        except Exception:
            # The frame may have been removed before the response event arrived.
            referer = ""
        size = len(address.encode()) + len(mime.encode()) + len(referer.encode())
        if len(self.responses) >= MAX_EVENTS or self.used + size > MAX_EVENT_BYTES:
            self.truncated = True
            return
        self.used += size
        self.responses[address] = {
            "url": address, "mime": mime, "attachment": attachment, "referer": referer,
        }


def browser_path():
    for folder in ("PROGRAMFILES(X86)", "PROGRAMFILES", "LOCALAPPDATA"):
        for relative in ("Microsoft/Edge/Application/msedge.exe", "Google/Chrome/Application/chrome.exe"):
            candidate = Path(os.environ.get(folder, "")) / relative
            if candidate.is_file():
                return str(candidate)
    raise RuntimeError("动态网页抓取需要已安装的 Microsoft Edge 或 Google Chrome")


def fetch(request):
    # The app's explicit proxy setting is authoritative for this isolated worker.
    for name in list(os.environ):
        if name.lower().endswith("_proxy"):
            os.environ.pop(name, None)
    url = request.get("url", "")
    if urlsplit(url).scheme not in {"http", "https"}:
        raise ValueError("网页抓取只支持 HTTP 或 HTTPS")
    proxy = request.get("proxy") or None
    capture = NetworkCapture()
    dynamic = bool(request.get("dynamic"))
    if dynamic:
        page = StealthyFetcher.fetch(
            url, executable_path=browser_path(), headless=True, timeout=25000, retries=1,
            wait=1200, network_idle=False, solve_cloudflare=False, google_search=False,
            proxy=proxy, page_setup=lambda browser_page: browser_page.on("response", capture.observe),
            selector_config={"adaptive": False}, additional_args={"accept_downloads": False},
        )
    else:
        page = Fetcher.get(
            url, timeout=25, retries=1, max_redirects=8, proxy=proxy,
            stealthy_headers=False, follow_redirects=True,
            selector_config={"adaptive": False},
        )
    if page.status >= 400:
        raise ValueError(f"网页请求失败（HTTP {page.status}）")
    if len(page.body) > MAX_PAGE_BYTES:
        raise ValueError("网页超过 4 MiB 解析上限")
    # Scrapling encodes the browser's rendered DOM as UTF-8.
    html = page.body.decode("utf-8" if dynamic else page.encoding, errors="replace")
    if len(html.encode()) > MAX_PAGE_BYTES:
        raise ValueError("网页超过 4 MiB 解析上限")
    return {
        "protocol": "capture-v1", "url": str(page.url), "html": html,
        "responses": list(capture.responses.values()), "truncated": capture.truncated,
    }


def main():
    for stream in (sys.stdin, sys.stdout, sys.stderr):
        if stream is not None:
            stream.reconfigure(encoding="utf-8")
    logging.disable(logging.CRITICAL)
    try:
        request = json.loads(sys.stdin.readline(32768))
        result = fetch(request)
    except Exception as error:
        result = {"error": str(error)[:400]}
    sys.stdout.write(json.dumps(result, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 1 if "error" in result else 0


if __name__ == "__main__":
    raise SystemExit(main())