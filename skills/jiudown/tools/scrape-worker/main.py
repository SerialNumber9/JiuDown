import html
import json
import logging
import os
import sys
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit, urlunsplit

from scrapling.fetchers import Fetcher, StealthyFetcher

MAX_RESOURCES = 500
KINDS = {
    "image": {"jpg", "jpeg", "png", "webp", "gif", "avif", "svg", "bmp", "ico"},
    "video": {"mp4", "webm", "mkv", "mov", "m3u8", "mpd", "flv", "m4v"},
    "audio": {"mp3", "wav", "m4a", "ogg", "flac", "aac", "opus"},
    "torrent": {"torrent"},
    "file": {"pdf", "zip", "rar", "7z", "tar", "gz", "epub", "txt", "csv", "doc", "docx", "xls", "xlsx", "ppt", "pptx"},
}


def resource_kind(url):
    if urlsplit(url).scheme == "magnet":
        return "magnet"
    extension = unquote(urlsplit(url).path).rsplit(".", 1)[-1].lower()
    return next((kind for kind, extensions in KINDS.items() if extension in extensions), None)


def extract(page, captured=()):
    resources = {}
    base_url = str(page.url)
    base_tag = page.css("base[href]::attr(href)").get()
    base_url = urljoin(base_url, base_tag) if base_tag else base_url
    title = (page.css("title::text").get() or urlsplit(str(page.url)).hostname or "网页资源").strip()[:200]

    def add(raw, kind=None, label=""):
        if not raw or len(resources) >= MAX_RESOURCES:
            return
        absolute = urljoin(base_url, html.unescape(str(raw)).strip())
        try:
            parts = urlsplit(absolute)
            if parts.scheme not in {"http", "https", "magnet"} or len(absolute) > 16384:
                return
            if parts.scheme != "magnet":
                if not parts.hostname or parts.username or parts.password:
                    return
                absolute = urlunsplit(parts._replace(fragment=""))
        except ValueError:
            return
        kind = resource_kind(absolute) or kind
        if not kind or absolute in resources:
            return
        fallback = unquote(urlsplit(absolute).path.rsplit("/", 1)[-1]) or ("磁力链" if kind == "magnet" else kind)
        name = " ".join(str(label or fallback).split())[:180]
        resources[absolute] = {"url": absolute, "name": name, "kind": kind, "referer": str(page.url)}

    for node in page.css("a[href]"):
        attrs = node.attrib
        add(attrs["href"], "file" if "download" in attrs else None, attrs.get("download") or node.get_all_text())
    for selector, kind in [("img", "image"), ("video", "video"), ("audio", "audio"), ("source", None)]:
        for node in page.css(selector):
            attrs = node.attrib
            for attribute in ("data-original", "data-src", "src"):
                add(attrs.get(attribute), kind, attrs.get("alt", ""))
            srcset = attrs.get("srcset") or attrs.get("data-srcset")
            if srcset:
                add(srcset.split(",")[-1].strip().split(" ")[0], kind)
    for node in page.css("meta[content]"):
        marker = (node.attrib.get("property") or node.attrib.get("name") or "").lower()
        for kind, markers in {
            "image": {"og:image", "og:image:url", "twitter:image"},
            "video": {"og:video", "og:video:url", "og:video:secure_url"},
            "audio": {"og:audio", "og:audio:url"},
        }.items():
            if marker in markers:
                add(node.attrib["content"], kind)

    def structured(value, depth=0):
        if depth > 16:
            return
        if isinstance(value, dict):
            for key, child in value.items():
                if key in {"contentUrl", "downloadUrl", "image", "thumbnailUrl"}:
                    if isinstance(child, str):
                        add(child, "image" if key in {"image", "thumbnailUrl"} else None)
                structured(child, depth + 1)
        elif isinstance(value, list):
            for child in value[:MAX_RESOURCES]:
                structured(child, depth + 1)

    for script in page.css('script[type="application/ld+json"]'):
        try:
            structured(json.loads(script.css("::text").get() or ""))
        except (ValueError, RecursionError):
            continue
    for raw, kind in captured:
        add(raw, kind)
    return {"title": title, "resources": list(resources.values()), "truncated": len(resources) >= MAX_RESOURCES}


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
    captured = []
    if request.get("dynamic"):
        def observe(page):
            def on_response(response):
                kind = resource_kind(response.url)
                if kind and len(captured) < MAX_RESOURCES:
                    captured.append((response.url, kind))
            page.on("response", on_response)
        page = StealthyFetcher.fetch(
            url, executable_path=browser_path(), headless=True, timeout=25000, retries=1,
            wait=1200, network_idle=False, solve_cloudflare=False, google_search=False,
            proxy=proxy, page_setup=observe,
            selector_config={"adaptive": False},
        )
    else:
        page = Fetcher.get(
            url, timeout=25, retries=1, max_redirects=8, proxy=proxy,
            stealthy_headers=False, follow_redirects=True,
            selector_config={"adaptive": False},
        )
    if page.status >= 400:
        raise ValueError(f"网页请求失败（HTTP {page.status}）")
    result = extract(page, captured)
    if not result["resources"]:
        raise ValueError("没有找到可下载资源；如页面依赖脚本，可在设置中启用动态网页抓取")
    return result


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
