use crate::model::Link;

pub fn first_url(line: &str) -> Option<String> {
    let cleaned: String = line
        .chars()
        .filter(|character| !matches!(character, '\u{200B}'..='\u{200D}' | '\u{FEFF}'))
        .collect();
    for word in cleaned.split_whitespace() {
        let mut candidate = word;
        for (open, close) in [
            ('《', '》'),
            ('<', '>'),
            ('[', ']'),
            ('(', ')'),
            ('"', '"'),
            ('\'', '\''),
            ('“', '”'),
            ('‘', '’'),
        ] {
            if let Some(inner) = candidate
                .strip_prefix(open)
                .and_then(|inner| inner.strip_suffix(close))
            {
                candidate = inner;
            }
        }
        if let Some(decoded) = decode_legacy_link(candidate) {
            return Some(decoded);
        }
        if let Some(gateway) = normalize_ipfs(candidate) {
            return Some(gateway);
        }
        // A terminal character in a URL can be part of a signature or path.
        // Strip paired wrappers only; URL syntax determines the link itself.
        let url = if candidate.starts_with("www.") {
            url::Url::parse(&format!("https://{candidate}"))
        } else {
            url::Url::parse(candidate)
        };
        if let Ok(url) = url
            && matches!(
                url.scheme(),
                "http"
                    | "https"
                    | "magnet"
                    | "magnet-search"
                    | "ftp"
                    | "ftps"
                    | "rtmp"
                    | "rtmps"
                    | "rtsp"
                    | "mms"
            )
        {
            return Some(url.into());
        }
    }
    if let Some(pixiv) = pixiv_pid_shorthand(&cleaned) {
        return Some(pixiv);
    }
    if let Some(code) = catalog_code(&cleaned) {
        return Some(format!("magnet-search://{code}"));
    }
    for word in cleaned.split(|character: char| !character.is_ascii_alphanumeric()) {
        let bv = word.starts_with("BV") && word.len() == 12;
        let av = word
            .get(..2)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("av"))
            && word.len() >= 6
            && word[2..].bytes().all(|byte| byte.is_ascii_digit());
        if av {
            return Some(format!("https://www.bilibili.com/video/av{}", &word[2..]));
        }
        if bv {
            return Some(format!("https://www.bilibili.com/video/{word}"));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Torrent,
    MagnetSearch,
    Pixiv,
    XVideo,
    XProfile,
    File,
    Hls,
    Dash,
    Feed,
    DirectMp4,
    DirectMatroska,
    DirectAudio,
    Media,
    Inspect,
    Unsupported,
}

pub fn classify(link: &Link) -> Route {
    if link.torrent() {
        return Route::Torrent;
    }
    let Ok(url) = url::Url::parse(&link.url) else {
        return Route::Unsupported;
    };
    if url.scheme() == "magnet-search" {
        return Route::MagnetSearch;
    }
    if matches!(url.scheme(), "ftp" | "ftps" | "rtmp" | "rtmps" | "rtsp" | "mms") {
        return Route::Media;
    }
    if !matches!(url.scheme(), "http" | "https") {
        return Route::Unsupported;
    }
    if selected_x_video(&url) {
        return Route::XVideo;
    }
    if x_profile_username(&url).is_some() {
        return Route::XProfile;
    }
    if pixiv_target(&url).is_some() {
        return Route::Pixiv;
    }
    if link.direct_resource() {
        return Route::File;
    }
    match suffix(&url).as_deref() {
        Some("m3u8") => return Route::Hls,
        Some("mpd") => return Route::Dash,
        Some("rss" | "atom" | "xml" | "json") => return Route::Inspect,
        Some("mp4" | "m4v") => return Route::DirectMp4,
        Some("webm" | "mkv") => return Route::DirectMatroska,
        Some(suffix) if crate::audio_format::AudioKind::recognized_extension(suffix) => {
            return Route::DirectAudio;
        }
        _ => {}
    }
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if [
        "youtube.com",
        "youtu.be",
        "bilibili.com",
        "b23.tv",
        "douyin.com",
        "iesdouyin.com",
        "tiktok.com",
        "vimeo.com",
        "twitch.tv",
        "soundcloud.com",
        "nicovideo.jp",
        "x.com",
        "twitter.com",
        "instagram.com",
        "facebook.com",
        "dailymotion.com",
        "xiaohongshu.com",
        "xhslink.com",
        "weibo.com",
        "weibo.cn",
        "pixiv.net",
        "reddit.com",
        "redd.it",
        "pinterest.com",
        "tumblr.com",
        "threads.net",
        "threads.com",
        "bsky.app",
        "kick.com",
        "rumble.com",
        "bandcamp.com",
        "mixcloud.com",
        "kuaishou.com",
        "acfun.cn",
        "music.163.com",
        "y.music.163.com",
    ]
    .iter()
    .any(|domain| host_matches(host, domain))
    {
        return Route::Media;
    }
    match kind(&url) {
        Some("video" | "audio") => Route::Media,
        Some("torrent") => Route::Torrent,
        Some(_) => Route::File,
        None => Route::Inspect,
    }
}

/// The final number selects a media attachment within the post, not a playlist.
pub fn selected_x_video(url: &url::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    if !matches!(url.scheme(), "https" | "http")
        || !(host_matches(host, "x.com") || host_matches(host, "twitter.com"))
    {
        return false;
    }
    let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
    let (post, index) = match parts.as_slice() {
        [_, "status", post, "video", index]
        | ["i", "web", "status", post, "video", index]
        | ["statuses", post, "video", index] => (*post, *index),
        _ => return false,
    };
    let positive = |s: &str| {
        !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && s.bytes().any(|c| c != b'0')
    };
    positive(post) && positive(index)
}

/// Matches an X/Twitter user profile URL such as `https://x.com/username` or `https://x.com/username/media`.
pub(crate) fn x_profile_username(url: &url::Url) -> Option<String> {
    let host = url.host_str().unwrap_or_default();
    if !matches!(url.scheme(), "https" | "http")
        || !(host_matches(host, "x.com") || host_matches(host, "twitter.com"))
    {
        return None;
    }
    let parts: Vec<_> = url
        .path()
        .trim_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    let username = match parts.as_slice() {
        [user] => *user,
        [user, tab]
            if matches!(
                tab.to_ascii_lowercase().as_str(),
                "media" | "posts" | "with_replies" | "highlights" | "likes"
            ) =>
        {
            *user
        }
        _ => return None,
    };
    let lower = username.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "home"
            | "explore"
            | "notifications"
            | "messages"
            | "i"
            | "search"
            | "settings"
            | "compose"
            | "login"
            | "logout"
            | "signup"
            | "tos"
            | "privacy"
            | "intent"
            | "share"
            | "hashtag"
            | "statuses"
            | "jobs"
            | "lists"
            | "communities"
            | "bookmarks"
            | "grok"
            | "premium"
    ) {
        return None;
    }
    let valid = !username.is_empty()
        && username.len() <= 15
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    valid.then(|| username.to_owned())
}

pub fn host_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

pub fn suffix(url: &url::Url) -> Option<String> {
    let tail = percent_encoding::percent_decode_str(url.path().rsplit('/').next()?)
        .decode_utf8()
        .ok()?;
    let (_, suffix) = tail.rsplit_once('.')?;
    Some(suffix.to_ascii_lowercase())
}

pub fn kind(url: &url::Url) -> Option<&'static str> {
    match suffix(url)?.as_str() {
        "torrent" => Some("torrent"),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi" | "flv" | "ts" | "m3u8" | "mpd" => {
            Some("video")
        }
        value if crate::audio_format::AudioKind::recognized_extension(value) => Some("audio"),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif" | "svg" | "bmp" | "ico" | "tif"
        | "tiff" => Some("image"),
        "pdf" | "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "epub" | "txt" | "csv"
        | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "msi" | "exe" | "apk" | "dmg"
        | "iso" | "json" | "xml" | "odt" | "ods" | "vtt" | "srt" | "wasm" | "woff" | "woff2"
        | "ttf" | "otf" | "ttc" | "eot" => Some("file"),
        _ => None,
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for byte in input.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn decode_legacy_link(candidate: &str) -> Option<String> {
    let lower = candidate.to_ascii_lowercase();
    let decoded = if lower.starts_with("thunder://") {
        let raw = decode_base64(&candidate["thunder://".len()..])?;
        let text = String::from_utf8(raw).ok()?;
        text.strip_prefix("AA")?.strip_suffix("ZZ")?.to_owned()
    } else if lower.starts_with("qqdl://") {
        let raw = decode_base64(&candidate["qqdl://".len()..])?;
        String::from_utf8(raw).ok()?
    } else if lower.starts_with("flashget://") {
        let payload = candidate["flashget://".len()..]
            .split('&')
            .next()
            .unwrap_or("");
        let raw = decode_base64(payload)?;
        let text = String::from_utf8(raw).ok()?;
        text.strip_prefix("[FLASHGET]")?
            .strip_suffix("[FLASHGET]")?
            .to_owned()
    } else {
        return None;
    };
    let parsed = url::Url::parse(decoded.trim()).ok()?;
    matches!(
        parsed.scheme(),
        "http" | "https" | "magnet" | "ftp" | "ftps" | "rtmp" | "rtmps" | "rtsp" | "mms"
    )
    .then(|| parsed.into())
}

fn normalize_ipfs(candidate: &str) -> Option<String> {
    let lower = candidate.to_ascii_lowercase();
    if lower.starts_with("ipfs://") {
        let rest = candidate["ipfs://".len()..].trim_start_matches('/');
        if !rest.is_empty() {
            return Some(format!("https://ipfs.io/ipfs/{rest}"));
        }
    } else if lower.starts_with("ipns://") {
        let rest = candidate["ipns://".len()..].trim_start_matches('/');
        if !rest.is_empty() {
            return Some(format!("https://ipfs.io/ipns/{rest}"));
        }
    }
    None
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PixivTarget {
    Artwork(String),
    User(String),
}

pub fn pixiv_target(url: &url::Url) -> Option<PixivTarget> {
    let host = url.host_str().unwrap_or_default();
    if !matches!(url.scheme(), "http" | "https") || !host_matches(host, "pixiv.net") {
        return None;
    }
    let parts: Vec<_> = url
        .path()
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let trimmed = match parts.as_slice() {
        ["en", rest @ ..] => rest,
        other => other,
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match trimmed {
        ["artworks", pid] if all_digits(pid) => Some(PixivTarget::Artwork((*pid).to_owned())),
        ["users", uid] | ["users", uid, "artworks" | "illustrations" | "manga"]
            if all_digits(uid) =>
        {
            Some(PixivTarget::User((*uid).to_owned()))
        }
        ["member_illust.php"] => url
            .query_pairs()
            .find(|(k, v)| k == "illust_id" && all_digits(v))
            .map(|(_, v)| PixivTarget::Artwork(v.into_owned())),
        _ => None,
    }
}

fn pixiv_pid_shorthand(line: &str) -> Option<String> {
    for raw in line.split_whitespace() {
        let token = raw.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':');
        let lower = token.to_ascii_lowercase();
        let pid = lower
            .strip_prefix("pixiv:")
            .or_else(|| lower.strip_prefix("pid:"));
        if let Some(pid) = pid
            && pid.len() >= 4
            && pid.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(format!("https://www.pixiv.net/artworks/{pid}"));
        }
    }
    None
}

pub(crate) fn catalog_code(line: &str) -> Option<String> {
    for raw in line.split_whitespace() {
        let token = raw.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let Some((prefix, number)) = token.split_once('-') else {
            continue;
        };
        if (2..=6).contains(&prefix.len())
            && (2..=5).contains(&number.len())
            && prefix.bytes().all(|b| b.is_ascii_alphabetic())
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            return Some(format!("{}-{}", prefix.to_ascii_uppercase(), number));
        }
    }
    None
}

pub fn remote_torrent(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && kind(&url) == Some("torrent"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_signed_path_and_query_punctuation() {
        for uri in [
            "https://example.invalid/x?sig=a!",
            "https://example.invalid/path)",
            "https://example.invalid/item?a=1&b=x%2Fy=",
        ] {
            assert_eq!(first_url(&format!("分享 <{uri}>")).as_deref(), Some(uri));
            assert_eq!(first_url(uri).as_deref(), Some(uri));
        }
        assert!(first_url("save123456").is_none());
    }

    #[test]
    fn rules_keep_host_boundaries_and_ignore_query_extensions() {
        for (url, route) in [
            ("https://m.youtube.com/watch?v=abc.zip", Route::Media),
            ("https://youtube.com.example.org/file.pdf", Route::File),
            ("https://example.org/watch?f=clip.mp4", Route::Inspect),
            ("https://example.org/list.M3U8?signature=abc", Route::Hls),
            (
                "https://example.org/clip.MP4?signature=abc",
                Route::DirectMp4,
            ),
            ("https://example.org/linux.TORRENT?key=123", Route::Torrent),
            ("https://example.org/image.webp", Route::File),
            ("magnet:?xt=urn:btmh:1220abc", Route::Torrent),
            ("file:///C:/users", Route::Unsupported),
        ] {
            assert_eq!(classify(&Link::new(url.to_owned(), 0)), route, "{url}");
        }
    }

    #[test]
    fn classifies_x_profile_urls_and_ignores_reserved_or_status_paths() {
        for url in [
            "https://x.com/sample_user",
            "https://x.com/sample_user/",
            "https://x.com/sample_user/media",
            "https://twitter.com/sample_user/posts",
        ] {
            assert_eq!(
                classify(&Link::new(url.to_owned(), 0)),
                Route::XProfile,
                "{url}"
            );
        }
        for (url, expected) in [
            ("https://x.com/home", Route::Media),
            ("https://x.com/explore", Route::Media),
            ("https://x.com/sample_user/status/1234567890", Route::Media),
            (
                "https://x.com/sample_user/status/1234567890/video/1",
                Route::XVideo,
            ),
        ] {
            assert_eq!(classify(&Link::new(url.to_owned(), 0)), expected, "{url}");
        }
    }

    #[test]
    fn recognizes_catalog_codes_as_magnet_search() {
        assert_eq!(
            first_url("abc-123"),
            Some("magnet-search://ABC-123".to_owned())
        );
        assert_eq!(
            classify(&Link::new("magnet-search://ABC-123".to_owned(), 0)),
            Route::MagnetSearch
        );
        assert_eq!(first_url("not-a-code"), None);
    }

    #[test]
    fn decodes_legacy_links_ipfs_and_extra_protocols() {
        // AAhttps://example.com/a.mp4ZZ in base64
        assert_eq!(
            first_url("thunder://QUFodHRwczovL2V4YW1wbGUuY29tL2EubXA0Wlo="),
            Some("https://example.com/a.mp4".to_owned())
        );
        // https://example.com/b.zip in base64
        assert_eq!(
            first_url("qqdl://aHR0cHM6Ly9leGFtcGxlLmNvbS9iLnppcA=="),
            Some("https://example.com/b.zip".to_owned())
        );
        // [FLASHGET]https://example.com/c.mkv[FLASHGET] in base64
        assert_eq!(
            first_url("flashget://W0ZMQVNIR0VUXWh0dHBzOi8vZXhhbXBsZS5jb20vYy5ta3ZbRkxBU0hHRVRd&123"),
            Some("https://example.com/c.mkv".to_owned())
        );
        assert_eq!(
            first_url("ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi/video.mp4"),
            Some("https://ipfs.io/ipfs/bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi/video.mp4".to_owned())
        );
        for url in [
            "rtmp://live.example.com/app/stream",
            "rtsp://cam.example.com/live",
            "ftp://ftp.example.com/pub/file.iso",
            "https://www.xiaohongshu.com/explore/123456",
            "https://weibo.com/123456/abcdef",
            "https://www.reddit.com/r/videos/comments/abc/title/",
            "https://bsky.app/profile/example.bsky.social/post/123",
        ] {
            assert_eq!(classify(&Link::new(url.to_owned(), 0)), Route::Media, "{url}");
        }
        assert_eq!(
            first_url("pid:12345678"),
            Some("https://www.pixiv.net/artworks/12345678".to_owned())
        );
        assert_eq!(
            first_url("pixiv:87654321"),
            Some("https://www.pixiv.net/artworks/87654321".to_owned())
        );
        for url in [
            "https://www.pixiv.net/artworks/12345678",
            "https://www.pixiv.net/en/artworks/12345678",
            "https://www.pixiv.net/users/998877",
            "https://www.pixiv.net/users/998877/illustrations",
        ] {
            assert_eq!(classify(&Link::new(url.to_owned(), 0)), Route::Pixiv, "{url}");
        }
    }
}
