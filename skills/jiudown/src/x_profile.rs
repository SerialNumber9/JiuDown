use std::{collections::HashSet, time::Duration};

use serde_json::{Value, json};
use url::Url;

use crate::model::Config;

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

pub fn profile_username(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    let is_x = host == "x.com"
        || host.ends_with(".x.com")
        || host == "twitter.com"
        || host.ends_with(".twitter.com");
    if !matches!(url.scheme(), "http" | "https") || !is_x {
        return None;
    }
    let parts: Vec<_> = url
        .path()
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let username = match parts.as_slice() {
        [u] => *u,
        [u, tab]
            if matches!(
                tab.to_ascii_lowercase().as_str(),
                "media" | "posts" | "with_replies" | "highlights" | "likes"
            ) =>
        {
            *u
        }
        _ => return None,
    };
    let lower = username.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "home" | "explore" | "notifications" | "messages" | "i" | "search" | "settings"
            | "compose" | "login" | "logout" | "signup" | "intent" | "share" | "hashtag"
            | "statuses" | "lists" | "communities" | "bookmarks" | "grok" | "premium"
    ) {
        return None;
    }
    let valid = !username.is_empty()
        && username.len() <= 15
        && username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    valid.then(|| username.to_owned())
}

pub fn discover(url: &str, config: &Config) -> Result<Value, String> {
    let username = profile_username(url).ok_or_else(|| "invalid X profile URL".to_owned())?;
    let profile_url = format!("https://x.com/{username}");

    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(DESKTOP_UA);
    if !config.proxy.is_empty() {
        let proxy = reqwest::Proxy::all(&config.proxy).map_err(|err| err.to_string())?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|err| err.to_string())?;
    let endpoint = format!("https://syndication.twitter.com/srv/timeline-profile/screen-name/{username}");
    let response = client
        .get(&endpoint)
        .header("Accept", "text/html,application/xhtml+xml,*/*;q=0.8")
        .send()
        .map_err(|err| format!("failed to fetch X timeline: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("X timeline returned HTTP {}", response.status().as_u16()));
    }
    let html = response.text().map_err(|err| err.to_string())?;
    let json_data = extract_next_data(&html)
        .ok_or_else(|| "no timeline data found on X profile page".to_owned())?;

    let mut collector = Collector::new(&username, &profile_url);
    collector.walk(&json_data);

    if collector.resources.is_empty() {
        return Err(format!("no downloadable images or videos found for @{username}"));
    }

    let title = match collector.display_name {
        Some(name) if !name.is_empty() => format!("{name} (@{username})"),
        _ => format!("@{username}"),
    };
    let folder = safe_folder_name(&title, &username);
    Ok(json!({
        "username": username,
        "title": title,
        "folder": folder,
        "count": collector.resources.len(),
        "resources": collector.resources,
        "copyright_notice": "Only save or reuse content you are authorized to use. Check copyright and license terms before keeping any resource.",
    }))
}

fn extract_next_data(html: &str) -> Option<Value> {
    let marker = "id=\"__NEXT_DATA__\"";
    let start = html.find(marker)?;
    let gt = html[start..].find('>')? + start + 1;
    let end = html[gt..].find("</script>")? + gt;
    serde_json::from_str(&html[gt..end]).ok()
}

struct Collector {
    username: String,
    referer: String,
    display_name: Option<String>,
    seen: HashSet<String>,
    resources: Vec<Value>,
}

impl Collector {
    fn new(username: &str, referer: &str) -> Self {
        Self {
            username: username.to_owned(),
            referer: referer.to_owned(),
            display_name: None,
            seen: HashSet::new(),
            resources: Vec::new(),
        }
    }

    fn walk(&mut self, value: &Value) {
        match value {
            Value::Object(map) => {
                if self.display_name.is_none()
                    && let Some(screen) = map.get("screen_name").and_then(Value::as_str)
                    && screen.eq_ignore_ascii_case(&self.username)
                    && let Some(name) = map.get("name").and_then(Value::as_str)
                    && !name.trim().is_empty()
                {
                    self.display_name = Some(name.trim().to_owned());
                }
                if let Some(media) = map
                    .get("extended_entities")
                    .and_then(|e| e.get("media"))
                    .and_then(Value::as_array)
                {
                    for item in media {
                        self.push_media(item);
                    }
                } else if let Some(media) = map
                    .get("entities")
                    .and_then(|e| e.get("media"))
                    .and_then(Value::as_array)
                {
                    for item in media {
                        self.push_media(item);
                    }
                }
                for child in map.values() {
                    self.walk(child);
                }
            }
            Value::Array(items) => {
                for child in items {
                    self.walk(child);
                }
            }
            _ => {}
        }
    }

    fn push_media(&mut self, item: &Value) {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("photo");
        match kind {
            "video" | "animated_gif" => {
                if let Some(best) = best_video_variant(item) {
                    self.push_url(best, "video");
                }
            }
            _ => {
                if let Some(raw) = item
                    .get("media_url_https")
                    .or_else(|| item.get("media_url"))
                    .and_then(Value::as_str)
                {
                    self.push_url(upgrade_pbs_image(raw), "image");
                }
            }
        }
    }

    fn push_url(&mut self, url: String, kind: &str) {
        let key = canonical_key(&url);
        if !self.seen.insert(key) {
            return;
        }
        let idx = self.resources.len() + 1;
        let ext = if kind == "video" { "mp4" } else { "jpg" };
        self.resources.push(json!({
            "url": url,
            "name": format!("@{}_{:03}.{}", self.username, idx, ext),
            "kind": kind,
            "referer": self.referer,
            "selected": true,
        }));
    }
}

fn best_video_variant(item: &Value) -> Option<String> {
    let variants = item.get("video_info")?.get("variants")?.as_array()?;
    variants
        .iter()
        .filter(|v| {
            v.get("content_type")
                .and_then(Value::as_str)
                .is_some_and(|ct| ct.eq_ignore_ascii_case("video/mp4"))
        })
        .filter_map(|v| {
            let url = v.get("url").and_then(Value::as_str)?;
            let bitrate = v.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
            Some((bitrate, url.to_owned()))
        })
        .max_by_key(|(b, _)| *b)
        .map(|(_, url)| url)
}

fn upgrade_pbs_image(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    if url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("pbs.twimg.com"))
    {
        url.set_query(Some("name=orig"));
    }
    url.into()
}

fn canonical_key(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    url.set_fragment(None);
    if url
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("pbs.twimg.com"))
    {
        url.set_query(None);
    }
    url.into()
}

fn safe_folder_name(title: &str, username: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("@{username}")
    } else {
        trimmed.chars().take(80).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_x_profile_and_extracts_media() {
        assert_eq!(
            profile_username("https://x.com/sample_user/media"),
            Some("sample_user".to_owned())
        );
        assert_eq!(profile_username("https://x.com/home"), None);
        assert_eq!(
            safe_folder_name("Creator: A/B", "sample_user"),
            "Creator_ A_B"
        );
    }
}
