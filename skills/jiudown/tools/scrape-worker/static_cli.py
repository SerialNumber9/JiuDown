"""Static CLI for a source-only skill installation. Python 3.9+, no pip."""
import json
import shutil
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urldefrag, urljoin, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from resource_types import MAX_RESOURCES, resource_kind

NOTICE = ("Only save or reuse content you are authorized to use. "
          "Check copyright and license terms before keeping any resource.")
LIMIT = 8 * 1024 * 1024
USAGE = "doctor | read URL | fetch URL --out FILE | download URL --out FILE"


def validate(url):
    parts = urlsplit(url)
    if (parts.scheme not in ("http", "https") or not parts.hostname
            or parts.username is not None or len(url) > 16384):
        raise ValueError("Expected an HTTP(S) URL without credentials")
    return url


class Redirects(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return super().redirect_request(req, fp, code, msg, headers, validate(newurl))


class Page(HTMLParser):
    def __init__(self, url):
        super().__init__()
        self.url = self.base = url
        self.title = []
        self.in_title = False
        self.resources = {}

    def handle_data(self, data):
        if self.in_title:
            self.title.append(data)

    def handle_endtag(self, tag):
        if tag == "title":
            self.in_title = False

    def handle_starttag(self, tag, attrs):
        attr = dict(attrs)
        if tag == "title":
            self.in_title = True
        raw = attr.get("href" if tag in ("a", "base") else "src")
        if not raw or len(self.resources) >= MAX_RESOURCES:
            return
        try:
            url = validate(urldefrag(urljoin(self.base, raw.strip())).url)
        except ValueError:
            return
        if tag == "base":
            self.base = url
            return
        if tag not in ("img", "video", "audio", "source", "a"):
            return
        kind = resource_kind(url) or {"img": "image", "video": "video", "audio": "audio"}.get(tag)
        if kind and url not in self.resources:
            name = attr.get("alt") or unquote(urlsplit(url).path.split("/")[-1]) or kind
            self.resources[url] = dict(url=url, name=name[:180], kind=kind,
                                       referer=self.url, selected=True)


def save(path, writer):
    # Never derive a local path from page metadata or replace an existing file.
    with path.open("xb") as output:
        try:
            writer(output)
            output.flush()
        except BaseException:
            output.close()
            path.unlink(missing_ok=True)
            raise


def run(args):
    if args == ["doctor"]:
        return dict(ok=True, runtime="python-static", commands=["read", "fetch", "download"],
                    native=False, dynamic=False)
    if args in (["help"], ["--help"]):
        return dict(usage=USAGE)
    if "--dynamic" in args:
        raise ValueError("Dynamic rendering requires the native skill and scrape worker")
    if len(args) == 4 and args[0] in ("fetch", "download") and args[2] == "--out":
        path = Path(args[3])
    elif len(args) != 2 or args[0] != "read":
        raise ValueError("Static mode supports: " + USAGE)
    request = Request(validate(args[1]), headers={"User-Agent": "JiuDown/0.2"})
    with build_opener(Redirects()).open(request, timeout=30) as response:
        if args[0] == "download":
            save(path, lambda output: shutil.copyfileobj(response, output))
            return dict(path=str(path), bytes=path.stat().st_size)
        body = response.read(LIMIT + 1)
        if len(body) > LIMIT:
            raise ValueError("Page exceeds 8 MiB")
        page = Page(response.url)
        page.feed(body.decode(response.headers.get_content_charset() or "utf-8", "replace"))
        page.close()
        result = dict(url=response.url, title="".join(page.title).strip()[:200],
                      resources=list(page.resources.values()), dynamic=False,
                      truncated=len(page.resources) >= MAX_RESOURCES, copyright_notice=NOTICE)
        if args[0] == "fetch":
            save(path, lambda output: output.write(body))
            result["path"] = str(path)
        return result


if __name__ == "__main__":
    argv = sys.argv[1:]
    command = argv[0] if argv else ""
    try:
        print(json.dumps(dict(command=command, ok=True, data=run(argv))))
    except Exception as error:
        print(json.dumps(dict(command=command, ok=False,
                              error=dict(code="static_error", message=str(error)))))
        sys.exit(1)
