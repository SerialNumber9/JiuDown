"""Select page-owned preview metadata without executing scripts or fetching images."""
import json
import re
from urllib.parse import parse_qs, urldefrag, urljoin, urlsplit


def site(host, domain):
    return host == domain or host.endswith("." + domain)


def placeholder(parts):
    host, path = parts.hostname or "", parts.path.lower()
    return ((site(host, "hdslb.com") and path.split("@")[0].endswith("/transparent.png"))
            or (site(host, "pximg.net") and path.startswith("/www/images/pixiv_logo")))


def image_url(base, raw):
    if not raw or not raw.strip() or len(raw) > 16384:
        return None
    try:
        url = urldefrag(urljoin(base, raw.strip())).url
        parts = urlsplit(url)
        if (len(url) <= 16384 and parts.scheme in ("http", "https") and parts.hostname
                and parts.username is None and not placeholder(parts)):
            return url
    except ValueError:
        pass
    return None


def youtube_title(scripts, video_id):
    # Bind the overlay to the current watch endpoint, never a recommendation.
    for text in scripts:
        match = re.search(r"\bytInitialData\s*=\s*", text)
        if not match:
            continue
        try:
            data, _ = json.JSONDecoder().raw_decode(text, match.end())
            if data["currentVideoEndpoint"]["watchEndpoint"]["videoId"] != video_id:
                continue
            details = data["playerOverlays"]["playerOverlayRenderer"]["videoDetails"]
            title = details["playerOverlayVideoDetailsRenderer"]["title"]["simpleText"]
            if isinstance(title, str) and title.strip():
                return title.strip()
        except (KeyError, TypeError, ValueError, RecursionError):
            continue
    return None


def backgrounds(styles):
    for style in styles:
        if style and "ytimg.com" in style:
            yield from re.findall(r"""url\(\s*['"]?([^'")\s]+)""", style)


def preview(url, base, title, metadata, links, scripts, styles=()):
    parts = urlsplit(url)
    host = parts.hostname or ""
    meta = {}
    for attrs in metadata:
        key = (attrs.get("property") or attrs.get("name") or "").lower()
        if attrs.get("content"):
            meta.setdefault(key, attrs["content"].strip())
    title = title.strip() or meta.get("og:title", "")
    candidates = [meta.get(key) for key in ("og:image", "og:image:url", "twitter:image", "twitter:image:src")]
    if site(host, "pixiv.net") and "/artworks/" in parts.path:
        title = meta.get("twitter:title") or title
    if site(host, "youtube.com") and parts.path == "/watch":
        video_id = parse_qs(parts.query).get("v", [""])[0]
        if re.fullmatch(r"[\w-]{11}", video_id, re.ASCII):
            if title.strip(" -") in ("", "YouTube"):
                title = meta.get("og:title") or youtube_title(scripts, video_id) or ""
            candidates.extend(links)
            candidates.extend(backgrounds(styles))
            for raw in candidates:
                image = image_url(base, raw)
                if image:
                    thumb = urlsplit(image)
                    if site(thumb.hostname, "ytimg.com") and thumb.path.startswith(
                            (f"/vi/{video_id}/", f"/vi_webp/{video_id}/")):
                        return title[:200], image
            return title[:200], None
    for raw in candidates:
        image = image_url(base, raw)
        if image:
            return title[:200], image
    return title[:200], None
