use url::Url;

use crate::routing;

pub(crate) fn http_url(raw: &str) -> Option<Url> {
    if raw.len() > 16_384 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url)
}

fn mime_essence(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

pub(crate) fn declared_kind(value: &str) -> Option<&'static str> {
    discovery_kind(&mime_essence(value))
}

fn discovery_kind(mime: &str) -> Option<&'static str> {
    match mime {
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("icon"),
        "application/font-woff"
        | "application/x-font-woff"
        | "application/vnd.ms-fontobject"
        | "application/x-font-ttf"
        | "application/x-font-otf" => Some("font"),
        value if value.starts_with("font/") => Some("font"),
        "text/vtt" | "application/x-subrip" => Some("subtitle"),
        "application/pdf"
        | "application/epub+zip"
        | "application/msword"
        | "application/vnd.ms-excel"
        | "application/vnd.ms-powerpoint" => Some("document"),
        value
            if value.starts_with("application/vnd.openxmlformats-officedocument.")
                || value.starts_with("application/vnd.oasis.opendocument.") =>
        {
            Some("document")
        }
        "application/zip"
        | "application/x-7z-compressed"
        | "application/vnd.rar"
        | "application/x-rar-compressed"
        | "application/gzip"
        | "application/x-xz"
        | "application/zstd"
        | "application/x-tar" => Some("archive"),
        "application/vnd.apple.mpegurl"
        | "application/x-mpegurl"
        | "application/mpegurl"
        | "audio/x-mpegurl"
        | "audio/mpegurl"
        | "application/dash+xml"
        | "application/x-matroska"
        | "application/matroska" => Some("video"),
        "application/x-bittorrent" => Some("torrent"),
        "text/csv" => Some("file"),
        value if value.starts_with("image/") => Some("image"),
        value if value.starts_with("audio/") => Some("audio"),
        value if value.starts_with("video/") => Some("video"),
        _ => None,
    }
}

pub(crate) fn mime_kind(mime: &str) -> Option<&'static str> {
    let hint = discovery_kind(mime)?;
    Some(crate::page_resources::Category::detail(hint).map_or(hint, |c| c.route()))
}

pub(crate) fn observed_kind(url: &Url, value: &str, attachment: bool) -> Option<&'static str> {
    let mime = mime_essence(value);
    if !attachment
        && (matches!(
            mime.as_str(),
            "video/mp2t"
                | "text/html"
                | "application/xhtml+xml"
                | "application/json"
                | "text/css"
                | "text/javascript"
                | "application/javascript"
                | "application/ecmascript"
                | "text/ecmascript"
        ) || mime.ends_with("+json"))
    {
        return None;
    }
    discovery_kind(&mime)
        .or(attachment.then_some("file"))
        .or_else(|| routing::kind(url))
}
