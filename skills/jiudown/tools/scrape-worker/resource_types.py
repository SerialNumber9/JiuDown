from urllib.parse import unquote, urlsplit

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
