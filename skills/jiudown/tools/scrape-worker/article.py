"""Extract bounded, query-focused passages without a browser or pip dependencies."""
import argparse
import re
from html.parser import HTMLParser
from http.client import HTTPException


class Article(HTMLParser):
    blocks = set("p div h1 h2 h3 h4 section article main li br pre blockquote dd dt tr".split())
    skip = set("script style nav footer aside figure form noscript svg template button select".split())
    void = set("area base br col embed hr img input link meta param source track wbr".split())

    def __init__(self):
        super().__init__()
        self.hidden = []
        self.parts = []
        self.rows = []
        self.brief = []
        self.title = ""
        self.tag = ""

    def flush(self):
        text = " ".join("".join(self.parts).split())
        self.parts.clear()
        if self.tag == "title":
            self.title = text[:180]
        elif text and (len(text) >= 28 or len(re.findall(r"[\u3400-\u9fff]", text)) >= 10):
            self.rows.extend(text[i:i+700] for i in range(0, len(text), 700))
        elif text and self.tag in ("p", "li", "pre", "dd", "td", "main", "article", "body", "div", ""):
            if text.casefold().strip(".… ") not in {"login", "log in", "sign in", "loading", "登录", "加载中"}:
                self.brief.append(text)

    def handle_starttag(self, tag, attrs):
        if self.hidden:
            if tag == self.hidden[-1]:
                self.hidden.append(tag)
            return
        attr = dict(attrs)
        label = (attr.get("class") or "") + " " + (attr.get("role") or "")
        if tag not in self.void | {"html", "body", "main", "article"} and (tag in self.skip or "hidden" in attr or
                attr.get("aria-hidden") == "true" or re.search(
                    r"(?:^|\s)(navigation|sidebar|toc|advertisement|infobox|navbox|breadcrumb|cookie-banner|mw-editsection|menu|mw-jump-link|mw-portlet|vector-header|vector-page-toolbar|mw-indicators|mw-notification-area|catlinks|hatnote|baseline-indicator|metadata|sistersitebox|printfooter|noprint|mw-empty-elt)(?:\s|$)", label, re.I)):
            self.hidden.append(tag)
        elif tag in self.blocks or tag == "title":
            self.flush()
            self.tag = tag

    def handle_endtag(self, tag):
        if self.hidden:
            if tag == self.hidden[-1]:
                self.hidden.pop()
        elif tag in self.blocks or tag == "title":
            self.flush()
            self.tag = ""

    def handle_data(self, data):
        if not self.hidden:
            self.parts.append(data)


def terms(query):
    q = query.casefold()
    return set(re.findall(r"[a-z0-9_]+", q)) | set(re.findall(r"(?=([\u3400-\u9fff]{2}))", q))


def select(html, query, budget, seen, count):
    parser = Article()
    parser.feed(html)
    parser.close()
    parser.flush()
    keys = terms(query)
    rows = list(dict.fromkeys(parser.rows or parser.brief))
    if keys and parser.rows:
        rows.extend(line for line in dict.fromkeys(parser.brief) if keys & terms(line))
    if keys:
        rows.sort(key=lambda line: -len(keys & terms(line)))
    result = []
    more = False
    for line in rows:
        key = re.sub(r"\W+", "", line.casefold())
        if not key or key in seen:
            continue
        candidate = "\n".join(result + [line])
        if count(candidate) > budget:
            more = True
            # Use the remaining space even after a short introductory paragraph.
            prefix = "\n".join(result) + ("\n" if result else "")
            lo, hi = 0, len(line)
            while lo + 1 < hi:
                mid = (lo + hi) // 2
                if count(prefix + line[:mid]) <= budget:
                    lo = mid
                else:
                    hi = mid
            if lo:
                part = line[:lo].rstrip()
                if part:
                    result.append(part)
            # A partial paragraph must still be eligible on another page.
            break
        result.append(line)
        seen.add(key)
    return dict(title=parser.title, text="\n".join(result), truncated=more)


class Arguments(argparse.ArgumentParser):
    def error(self, message):
        raise ValueError(message)


def run(args, fetch):
    parser = Arguments(prog="read --article", allow_abbrev=False, add_help=False)
    parser.add_argument("urls", nargs="+")
    parser.add_argument("--article", action="store_true")
    parser.add_argument("--query", default="")
    parser.add_argument("--budget", type=int)
    parser.add_argument("--more", action="store_true")
    opt = parser.parse_intermixed_args(args)
    if (opt.budget is not None and not 32 <= opt.budget <= 8192) or len(opt.urls) > 12:
        raise ValueError("Expected 1–12 URLs and 32–8192 tokens per page")
    try:
        import tiktoken
        encoding = tiktoken.get_encoding("o200k_base")
        count = lambda s: len(encoding.encode_ordinary(s))
        unit = "o200k_base"
    except (ImportError, OSError, ValueError):
        count = lambda s: len(s.encode("utf8"))
        unit = "utf8_bytes"
    seen = set()
    pages = []
    for url in dict.fromkeys(opt.urls):
        try:
            html = fetch(url)
            limit = opt.budget or (400 if unit == "o200k_base" else 1200)
            if opt.more:
                limit = min(8192, limit * 3)
            page = select(html, opt.query, limit, seen, count)
            if not page["text"]:
                page["warning"] = "No distinct readable text. Check source or use another reader."
            pages.append(dict(url=url, **page))
        except (ValueError, OSError, EOFError, LookupError, HTTPException) as exc:
            pages.append(dict(url=url, error=str(exc)[:180]))
    return dict(unit=unit, pages=pages)
