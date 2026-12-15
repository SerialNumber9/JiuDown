"""Static CLI for a source-only skill installation. Python 3.9+, no pip."""
import gzip
import io
import json
import shutil
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import quote, unquote, urldefrag, urljoin, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

from preview import placeholder, preview
from resource_types import MAX_RESOURCES, resource_kind

NOTICE = ("Only save or reuse content you are authorized to use. "
          "Check copyright and license terms before keeping any resource.")
LIMIT = 8 * 1024 * 1024
USAGE = "doctor | read URL [--preview | --article] | fetch URL --out FILE | download URL --out FILE"


def validate(url):
    parts = urlsplit(url)
    if (parts.scheme not in ("http", "https") or not parts.hostname
            or parts.username is not None or len(url) > 16384):
        raise ValueError("Expected an HTTP(S) URL without credentials")
    # Preserve existing escapes and reserved delimiters in signed links.
    if not parts.netloc.isascii():
        host = parts.hostname.encode("idna").decode("ascii")
        port = "" if parts.port is None else f":{parts.port}"
        url = parts._replace(netloc=host + port).geturl()
    encoded = quote(url, safe=":/?#[]@!$&'()*+,;=%")
    if len(encoded) > 16384:
        raise ValueError("Encoded URL too long")
    return encoded


class Redirects(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return super().redirect_request(req, fp, code, msg, headers, validate(newurl))


class Page(HTMLParser):
    def __init__(self, url, compact=False):
        super().__init__()
        self.url = self.base = url
        self.compact = compact
        self.title = []
        self.in_title = False
        self.resources = {}
        self.metadata = []
        self.links = []
        self.styles = []
        self.scripts = []
        self.in_script = False

    def get_preview(self):
        return preview(self.url, self.base, "".join(self.title), self.metadata, self.links, self.scripts, self.styles)

    def handle_data(self, data):
        if self.in_title:
            self.title.append(data)
        if self.in_script and "ytInitialData" in data:
            self.scripts.append(data)

    def handle_endtag(self, tag):
        if tag == "script":
            self.in_script = False
        if tag == "title":
            self.in_title = False

    def handle_starttag(self, tag, attrs):
        attr = dict(attrs)
        if "ytimg.com" in (attr.get("style") or ""):
            self.styles.append(attr["style"])
        if tag == "script":
            self.in_script = True
        elif tag == "meta":
            self.metadata.append(attr)
        elif tag == "link" and attr.get("as") == "image":
            self.links.append(attr.get("href"))
        if tag == "title":
            self.in_title = not self.title
        if self.compact and tag != "base":
            return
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
        if kind and url not in self.resources and not placeholder(urlsplit(url)):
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


def read_html(response):
    body = response.read(LIMIT + 1)
    if len(body) > LIMIT:
        raise ValueError("Page exceeds 8 MiB")
    encoding = response.headers.get("Content-Encoding", "identity").lower()
    if encoding in ("gzip", "x-gzip"):
        with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
            body = stream.read(LIMIT + 1)
        if len(body) > LIMIT:
            raise ValueError("Decoded page exceeds 8 MiB")
    elif encoding != "identity":
        raise ValueError("Unsupported page encoding: " + encoding)
    return body


def fetch_article(url):
    request = Request(validate(url), headers={"User-Agent": "JiuDown/0.2"})
    with build_opener(Redirects()).open(request, timeout=24) as response:
        if response.headers.get_content_maintype() != "text" and response.headers.get_content_type() != "application/xhtml+xml":
            raise ValueError("Expected an HTML or text page")
        body = read_html(response)
        return body.decode(response.headers.get_content_charset() or "utf-8", "replace")


def run(args):
    if args[:1] == ["read"] and "--article" in args:
        import article
        return article.run(args[1:], fetch_article)
    if args == ["doctor"]:
        return dict(ok=True, runtime="python-static", commands=["read", "fetch", "download"],
                    native=False, dynamic=False)
    if args in (["help"], ["--help"]):
        return dict(usage=USAGE)
    compact = len(args) == 3 and args[0] == "read" and "--preview" in args
    if compact:
        args = [a for a in args if a != "--preview"]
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
        body = read_html(response)
        page = Page(response.url, compact)
        page.feed(body.decode(response.headers.get_content_charset() or "utf-8", "replace"))
        page.close()
        title, image = page.get_preview()
        if compact:
            return dict(title=title, image=image, copyright_notice=NOTICE)
        if image and image not in page.resources and len(page.resources) < MAX_RESOURCES:
            page.resources[image] = dict(url=image, name=title or "image", kind="image",
                                         referer=response.url, selected=True)
        result = dict(url=response.url, title=title,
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
        data = run(argv)
        message = dict(command=command, ok=True, data=data)
        if "--preview" in argv or "--article" in argv:
            sys.stdout.buffer.write((json.dumps(message, ensure_ascii=False, separators=(",", ":")) + "\n").encode())
        else:
            print(json.dumps(message))
    except Exception as error:
        print(json.dumps(dict(command=command, ok=False,
                              error=dict(code="static_error", message=str(error)))))
        sys.exit(1)
