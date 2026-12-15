use std::{collections::HashSet, path::Path, time::Duration};

use scraper::{Html, Selector};
use serde_json::Value;
use url::Url;

use crate::{
    dynamic_page::{BrowserCookie, XGraphqlSeed},
    model::{Config, PageManifest, PageResource},
    page_resources::{Category, Focus},
    paths, process, routing, runtime,
};

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const X_WEB_BEARER: &str = "AAAAAAAAAAAAAAAAAAAAANRILgAAAAAAnNwIzUejRCOuH5E6I8xnZz4puTs%3D1Zv7ttfk8LF81IUq16cHjhLTvJu4FA33AGWWjCpTnA";
const X_MAX_RESOURCES: usize = 2000;
const X_MAX_GRAPHQL_PAGES: usize = 200;

pub fn discover(url: &str, config: &Config, ytdlp: &Path) -> Result<PageManifest, String> {
    let parsed = Url::parse(url).map_err(|_| "无效的 X 主页链接".to_owned())?;
    let username = routing::x_profile_username(&parsed)
        .ok_or_else(|| "未能识别 X 博主用户名".to_owned())?;
    let profile_url = format!("https://x.com/{username}");
    let media_url = format!("https://x.com/{username}/media");

    let mut collector = MediaCollector::new(&username, &profile_url);
    let mut errors: Vec<String> = Vec::new();
    let cookies = load_x_cookies(ytdlp, config);

    if !cookies.is_empty() {
        for target in [&media_url, &profile_url] {
            match crate::dynamic_page::capture_x_profile(target, config, &cookies) {
                Ok((graphql_bodies, dom_urls)) => {
                    for body in graphql_bodies {
                        if let Ok(json) = serde_json::from_str::<Value>(&body) {
                            collector.collect_json(&json);
                        }
                    }
                    for raw in dom_urls {
                        collector.add_raw_url(&raw);
                    }
                }
                Err(err) => errors.push(err),
            }
            if !collector.resources.is_empty() {
                break;
            }
        }
    } else {
        // Without user-authorized cookies, only fetch public non-sensitive content via syndication
        // without opening an interactive login window.
        match fetch_syndication(&username, config) {
            Ok(html) => {
                if let Some(json) = extract_next_data(&html) {
                    collector.collect_json(&json);
                }
            }
            Err(err) => errors.push(err),
        }
    }

    if collector.resources.is_empty() && !cookies.is_empty() {
        match fetch_syndication(&username, config) {
            Ok(html) => {
                if let Some(json) = extract_next_data(&html) {
                    collector.collect_json(&json);
                }
            }
            Err(err) => errors.push(err),
        }
    }

    if collector.resources.is_empty() {
        let detail = if cookies.is_empty() {
            if errors.is_empty() {
                format!(
                    "未在 @{username} 的公开时间线中发现可下载的媒体。如需全量抓取或访问受限/敏感内容，请由用户主动通过 x-auth 导入 Cookie 授权。"
                )
            } else {
                format!(
                    "未能从 @{username} 的公开时间线抓取媒体（如需全量抓取或访问受限/敏感内容，请由用户主动通过 x-auth 导入 Cookie 授权）：\n{}",
                    errors.join("\n")
                )
            }
        } else if errors.is_empty() {
            "该博主主页未发现可下载的图片或视频。".to_owned()
        } else {
            format!(
                "未能抓取 @{username} 的帖子媒体，请检查网络/代理设置或登录状态。\n{}",
                errors.join("\n")
            )
        };
        return Err(detail);
    }

    let title = match collector.display_name {
        Some(name) if !name.is_empty() => format!("{name} (@{username})"),
        _ => format!("@{username}"),
    };
    let folder = safe_folder_name(&title, &username);
    let primary_count = collector.resources.len();
    Ok(PageManifest {
        focus: Focus::Auto,
        primary_count,
        title,
        folder: Some(folder),
        resources: collector.resources,
        truncated: collector.truncated,
    })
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

pub fn saved_cookie_path() -> std::path::PathBuf {
    paths::data().join("x-cookies.txt")
}

pub fn x_cookie_status() -> (bool, bool, std::path::PathBuf) {
    let path = saved_cookie_path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let cookies = parse_x_cookies_text(&text);
    let has_auth = cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty());
    let has_ct0 = cookies.iter().any(|c| c.name == "ct0" && !c.value.is_empty());
    (has_auth, has_ct0, path)
}

pub fn import_x_cookies_from_text(text: &str) -> Result<usize, String> {
    let cookies = parse_x_cookies_text(text);
    if !cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty()) {
        return Err("未在提供的 Cookie 中找到有效的 auth_token（请导出 x.com 的 Netscape cookies.txt 或粘贴包含 auth_token 的 Cookie 头）".to_owned());
    }
    let path = saved_cookie_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut lines = vec!["# Netscape HTTP Cookie File".to_owned()];
    for c in &cookies {
        let domain = if c.domain.is_empty() { ".x.com" } else { c.domain.as_str() };
        let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        let path_str = if c.path.is_empty() { "/" } else { c.path.as_str() };
        let secure = if c.secure { "TRUE" } else { "FALSE" };
        let expires = if c.expires > 0.0 { c.expires as i64 } else { 0 };
        lines.push(format!("{domain}\t{include_sub}\t{path_str}\t{secure}\t{expires}\t{}\t{}", c.name, c.value));
    }
    std::fs::write(&path, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    Ok(cookies.len())
}

pub fn listen_x_auth_bridge(
    port: u16,
    expected_token: Option<&str>,
    timeout_secs: u64,
) -> Result<usize, String> {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::time::Instant;

    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("无法监听 127.0.0.1:{port}：{e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置非阻塞监听失败：{e}"))?;

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(5));
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let mut header_end = None;
                let mut content_length = 0usize;
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            raw.extend_from_slice(&buf[..n]);
                            if header_end.is_none() {
                                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                                    header_end = Some(pos + 4);
                                    let head = String::from_utf8_lossy(&raw[..pos]);
                                    for line in head.lines().skip(1) {
                                        if let Some((k, v)) = line.split_once(':') {
                                            if k.trim().eq_ignore_ascii_case("content-length") {
                                                content_length = v.trim().parse().unwrap_or(0);
                                            }
                                        }
                                    }
                                }
                            }
                            if let Some(end) = header_end {
                                if raw.len() >= end + content_length {
                                    break;
                                }
                            }
                            if raw.len() > 2 * 1024 * 1024 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }

                let Some(end) = header_end else {
                    continue;
                };
                let head_str = String::from_utf8_lossy(&raw[..end - 4]);
                let first_line = head_str.lines().next().unwrap_or("");
                let cors = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, X-JiuDown-Token\r\nConnection: close\r\n";

                if first_line.starts_with("OPTIONS ") {
                    let resp = format!("HTTP/1.1 204 No Content\r\n{cors}\r\n");
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }
                if !first_line.starts_with("POST /x-auth") {
                    let resp = format!("HTTP/1.1 404 Not Found\r\n{cors}Content-Length: 9\r\n\r\nNot Found");
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }

                if let Some(expected) = expected_token.filter(|t| !t.is_empty()) {
                    let mut provided = "";
                    for line in head_str.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("x-jiudown-token") {
                                provided = v.trim();
                            }
                        }
                    }
                    if provided != expected {
                        let msg = "Invalid X-JiuDown-Token";
                        let resp = format!(
                            "HTTP/1.1 403 Forbidden\r\n{cors}Content-Length: {}\r\n\r\n{msg}",
                            msg.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        continue;
                    }
                }

                let body_bytes = &raw[end..raw.len().min(end + content_length)];
                let body = String::from_utf8_lossy(body_bytes);
                match import_x_cookies_from_text(&body) {
                    Ok(count) => {
                        let msg = format!("{{\"ok\":true,\"imported\":{count}}}");
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\n{cors}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{msg}",
                            msg.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        return Ok(count);
                    }
                    Err(err) => {
                        let resp = format!(
                            "HTTP/1.1 400 Bad Request\r\n{cors}Content-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{err}",
                            err.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(err) => return Err(format!("本地接收监听出错：{err}")),
        }
    }
    Err(format!("等待浏览器插件同步超时（{timeout_secs} 秒）"))
}

pub fn import_x_cookies_from_browser(ytdlp: &Path, config: &Config) -> Result<usize, String> {
    if config.cookie_browser == "不使用" || config.cookie_browser.trim().is_empty() {
        return Err("请指定浏览器名称（如 edge、chrome、firefox）".to_owned());
    }
    let cookies = extract_x_cookies(ytdlp, config)?;
    if !cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty()) {
        return Err(format!(
            "未能从 {} 读取到有效的 X auth_token（Windows 上 Edge/Chrome 运行中可能锁定 Cookie 数据库；可关闭浏览器后重试，或使用 --cookies / --header 导入）",
            config.cookie_browser
        ));
    }
    let mut lines = vec!["# Netscape HTTP Cookie File".to_owned()];
    for c in &cookies {
        let domain = if c.domain.is_empty() { ".x.com" } else { c.domain.as_str() };
        let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        let path_str = if c.path.is_empty() { "/" } else { c.path.as_str() };
        let secure = if c.secure { "TRUE" } else { "FALSE" };
        let expires = if c.expires > 0.0 { c.expires as i64 } else { 0 };
        lines.push(format!("{domain}\t{include_sub}\t{path_str}\t{secure}\t{expires}\t{}\t{}", c.name, c.value));
    }
    let path = saved_cookie_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    std::fs::write(&path, lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    Ok(cookies.len())
}

fn load_x_cookies(ytdlp: &Path, config: &Config) -> Vec<BrowserCookie> {
    // 1. Explicit env var (file path or raw cookie header)
    if let Ok(raw) = std::env::var("JIUDOWN_X_COOKIES") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let content = std::fs::read_to_string(trimmed).unwrap_or_else(|_| trimmed.to_owned());
            let cookies = parse_x_cookies_text(&content);
            if cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty()) {
                return cookies;
            }
        }
    }
    // 2. Saved imported cookie file in data dir
    if let Ok(content) = std::fs::read_to_string(saved_cookie_path()) {
        let cookies = parse_x_cookies_text(&content);
        if cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty()) {
            return cookies;
        }
    }
    // 3. Extract directly from configured local browser
    extract_x_cookies(ytdlp, config).unwrap_or_default()
}

pub(crate) fn parse_x_cookies_text(text: &str) -> Vec<BrowserCookie> {
    let netscape = parse_netscape_x_cookies(text);
    if !netscape.is_empty() {
        return netscape;
    }
    // Fallback: parse raw Cookie header ("auth_token=...; ct0=...") or key=value lines
    let mut cookies = Vec::new();
    let stripped = text
        .trim()
        .strip_prefix("Cookie:")
        .or_else(|| text.trim().strip_prefix("cookie:"))
        .unwrap_or(text.trim());
    for part in stripped.split(|c| c == ';' || c == '\n' || c == '\r') {
        let pair = part.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim().trim_matches('"');
        if name.is_empty() || value.is_empty() {
            continue;
        }
        cookies.push(BrowserCookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: ".x.com".to_owned(),
            path: "/".to_owned(),
            secure: true,
            expires: 0.0,
        });
    }
    cookies
}

fn extract_x_cookies(ytdlp: &Path, config: &Config) -> Result<Vec<BrowserCookie>, String> {
    if config.cookie_browser == "不使用" {
        return Ok(Vec::new());
    }
    if runtime::available(ytdlp) {
        if let Ok(prepared) = runtime::prepare(ytdlp) {
            if let Ok(temp) = tempfile::NamedTempFile::new() {
                let cookie_path = temp.path().to_path_buf();
                let mut cmd = process::command(&prepared);
                cmd.args(["--ignore-config", "--no-warnings", "--skip-download", "--no-playlist"])
                    .arg("--cookies-from-browser")
                    .arg(&config.cookie_browser)
                    .arg("--cookies")
                    .arg(&cookie_path)
                    .arg("https://x.com/robots.txt");
                if !config.proxy.is_empty() {
                    cmd.arg("--proxy").arg(&config.proxy);
                }
                let _ = process::capture(cmd, None, Duration::from_secs(15), 2 * 1024 * 1024);
                let text = std::fs::read_to_string(&cookie_path).unwrap_or_default();
                drop(temp);
                let cookies = parse_netscape_x_cookies(&text);
                if cookies.iter().any(|c| c.name == "auth_token" && !c.value.is_empty()) {
                    return Ok(cookies);
                }
            }
        }
    }
    Ok(Vec::new())
}

fn parse_netscape_x_cookies(text: &str) -> Vec<BrowserCookie> {
    let mut cookies = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || (trimmed.starts_with('#') && !trimmed.starts_with("#HttpOnly_")) {
            continue;
        }
        let clean = trimmed.strip_prefix("#HttpOnly_").unwrap_or(trimmed);
        let cols: Vec<&str> = clean.split('\t').collect();
        if cols.len() < 7 {
            continue;
        }
        let domain = cols[0];
        let bare = domain.trim_start_matches('.');
        if !(routing::host_matches(bare, "x.com") || routing::host_matches(bare, "twitter.com")) {
            continue;
        }
        let path = cols[2];
        let secure = cols[3].eq_ignore_ascii_case("true");
        let expires = cols[4].parse::<f64>().unwrap_or(0.0);
        let name = cols[5];
        let value = cols[6];
        if name.is_empty() {
            continue;
        }
        cookies.push(BrowserCookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: domain.to_owned(),
            path: path.to_owned(),
            secure,
            expires,
        });
    }
    cookies
}

fn paginate_graphql(
    seed: &XGraphqlSeed,
    config: &Config,
    collector: &mut MediaCollector,
) -> Result<(), String> {
    let first_json: Value = serde_json::from_str(&seed.first_body)
        .map_err(|err| format!("解析 X GraphQL 首页响应失败：{err}"))?;
    collector.collect_json(&first_json);
    if collector.resources.len() >= X_MAX_RESOURCES {
        return Ok(());
    }

    let mut next_cursor = extract_bottom_cursor(&first_json);
    if next_cursor.is_none() {
        return Ok(());
    }

    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(DESKTOP_UA);
    if !config.proxy.is_empty() {
        let proxy = reqwest::Proxy::all(&config.proxy).map_err(|err| err.to_string())?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|err| err.to_string())?;
    let auth_header = format!("Bearer {X_WEB_BEARER}");
    let cookie_header = format!("auth_token={}; ct0={}", seed.auth_token, seed.ct0);

    let mut seen_cursors: HashSet<String> = HashSet::new();
    for _ in 0..X_MAX_GRAPHQL_PAGES {
        let Some(cursor) = next_cursor.take() else {
            break;
        };
        if !seen_cursors.insert(cursor.clone()) {
            break;
        }
        if collector.resources.len() >= X_MAX_RESOURCES {
            break;
        }

        let page_url = with_cursor_variable(&seed.request_url, &cursor)?;
        let response = client
            .get(&page_url)
            .header("Authorization", &auth_header)
            .header("x-csrf-token", &seed.ct0)
            .header("x-twitter-auth-type", "OAuth2Session")
            .header("x-twitter-active-user", "yes")
            .header("Cookie", &cookie_header)
            .header("Accept", "*/*")
            .header("Referer", &collector.referer)
            .send()
            .map_err(|err| format!("请求 X GraphQL 分页失败：{err}"))?;

        if !response.status().is_success() {
            return Err(format!(
                "X GraphQL 分页返回 HTTP {}",
                response.status().as_u16()
            ));
        }
        let body = response
            .text()
            .map_err(|err| format!("读取 X GraphQL 分页响应失败：{err}"))?;
        let json: Value = serde_json::from_str(&body)
            .map_err(|err| format!("解析 X GraphQL 分页响应失败：{err}"))?;

        let before = collector.resources.len();
        collector.collect_json(&json);
        if collector.resources.len() == before || collector.resources.len() >= X_MAX_RESOURCES {
            break;
        }

        next_cursor = extract_bottom_cursor(&json);
        std::thread::sleep(Duration::from_millis(150));
    }

    Ok(())
}

fn extract_bottom_cursor(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if let Some(entry_id) = map.get("entryId").and_then(Value::as_str)
                && entry_id.starts_with("cursor-bottom-")
            {
                let cursor = map
                    .get("content")
                    .and_then(|c| c.get("value"))
                    .and_then(Value::as_str)
                    .or_else(|| map.get("value").and_then(Value::as_str));
                if let Some(val) = cursor
                    && !val.is_empty()
                {
                    return Some(val.to_owned());
                }
            }
            for child in map.values() {
                if let Some(found) = extract_bottom_cursor(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(items) => {
            for child in items {
                if let Some(found) = extract_bottom_cursor(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn with_cursor_variable(request_url: &str, cursor: &str) -> Result<String, String> {
    let mut url = Url::parse(request_url).map_err(|err| format!("无效的 GraphQL URL：{err}"))?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    let mut updated = false;
    for (k, v) in url.query_pairs() {
        if k == "variables" {
            let mut vars: Value = serde_json::from_str(&v)
                .map_err(|err| format!("解析 GraphQL variables 失败：{err}"))?;
            let obj = vars
                .as_object_mut()
                .ok_or_else(|| "GraphQL variables 不是 JSON 对象".to_owned())?;
            obj.insert("cursor".to_owned(), Value::String(cursor.to_owned()));
            let serialized = serde_json::to_string(&vars)
                .map_err(|err| format!("序列化 GraphQL variables 失败：{err}"))?;
            pairs.push((k.into_owned(), serialized));
            updated = true;
        } else {
            pairs.push((k.into_owned(), v.into_owned()));
        }
    }
    if !updated {
        return Err("GraphQL URL 缺少 variables 参数".to_owned());
    }
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Ok(url.into())
}

fn fetch_syndication(username: &str, config: &Config) -> Result<String, String> {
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
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .map_err(|err| format!("请求 X 公开时间线失败：{err}"))?;
    if !response.status().is_success() {
        return Err(format!("X 公开时间线返回 HTTP {}", response.status().as_u16()));
    }
    response
        .text()
        .map_err(|err| format!("读取 X 公开时间线失败：{err}"))
}

fn extract_next_data(html: &str) -> Option<Value> {
    let document = Html::parse_document(html);
    let selector = Selector::parse("script#__NEXT_DATA__").ok()?;
    let script = document.select(&selector).next()?;
    let text = script.text().collect::<String>();
    serde_json::from_str(&text).ok()
}

struct MediaCollector {
    username: String,
    referer: String,
    display_name: Option<String>,
    seen: HashSet<String>,
    resources: Vec<PageResource>,
    truncated: bool,
}

impl MediaCollector {
    fn new(username: &str, referer: &str) -> Self {
        Self {
            username: username.to_owned(),
            referer: referer.to_owned(),
            display_name: None,
            seen: HashSet::new(),
            resources: Vec::new(),
            truncated: false,
        }
    }

    fn collect_json(&mut self, value: &Value) {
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
                if let Some(media_list) = map
                    .get("extended_entities")
                    .and_then(|e| e.get("media"))
                    .and_then(Value::as_array)
                {
                    for item in media_list {
                        self.collect_media_item(item);
                    }
                } else if let Some(media_list) = map
                    .get("entities")
                    .and_then(|e| e.get("media"))
                    .and_then(Value::as_array)
                {
                    for item in media_list {
                        self.collect_media_item(item);
                    }
                }
                for child in map.values() {
                    self.collect_json(child);
                }
            }
            Value::Array(items) => {
                for child in items {
                    self.collect_json(child);
                }
            }
            _ => {}
        }
    }

    fn collect_media_item(&mut self, item: &Value) {
        let media_type = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("photo");
        match media_type {
            "video" | "animated_gif" => {
                if let Some(best_url) = best_video_variant(item) {
                    self.push_resource(best_url, "video", Category::Video);
                }
            }
            _ => {
                if let Some(raw_url) = item
                    .get("media_url_https")
                    .or_else(|| item.get("media_url"))
                    .and_then(Value::as_str)
                {
                    let orig = upgrade_pbs_image(raw_url);
                    self.push_resource(orig, "image", Category::Image);
                }
            }
        }
    }

    fn add_raw_url(&mut self, raw: &str) {
        let Ok(parsed) = Url::parse(raw) else {
            return;
        };
        let host = parsed.host_str().unwrap_or_default();
        if host.eq_ignore_ascii_case("pbs.twimg.com") && parsed.path().starts_with("/media/") {
            let orig = upgrade_pbs_image(raw);
            self.push_resource(orig, "image", Category::Image);
        } else if host.eq_ignore_ascii_case("video.twimg.com")
            && (parsed.path().ends_with(".mp4") || parsed.path().ends_with(".m3u8"))
        {
            self.push_resource(raw.to_owned(), "video", Category::Video);
        }
    }

    fn push_resource(&mut self, url: String, kind: &str, category: Category) {
        let key = canonical_media_key(&url);
        if !self.seen.insert(key) {
            return;
        }
        if self.resources.len() >= X_MAX_RESOURCES {
            self.truncated = true;
            return;
        }
        let index = self.resources.len() + 1;
        let ext = guess_extension(&url, kind);
        let name = format!("@{}_{:03}.{}", self.username, index, ext);
        self.resources.push(PageResource {
            category: Some(category),
            url,
            name,
            kind: kind.to_owned(),
            referer: self.referer.clone(),
            selected: true,
        });
    }
}

fn best_video_variant(item: &Value) -> Option<String> {
    let variants = item
        .get("video_info")?
        .get("variants")?
        .as_array()?;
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
        .max_by_key(|(bitrate, _)| *bitrate)
        .map(|(_, url)| url)
}

fn upgrade_pbs_image(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    if !url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("pbs.twimg.com"))
    {
        return raw.to_owned();
    }
    let mut format = None;
    for (k, v) in url.query_pairs() {
        if k == "format" && !v.is_empty() {
            format = Some(v.into_owned());
            break;
        }
    }
    if let Some(fmt) = format {
        url.set_query(Some(&format!("format={fmt}&name=orig")));
    } else {
        url.set_query(Some("name=orig"));
    }
    url.into()
}

fn canonical_media_key(raw: &str) -> String {
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    url.set_fragment(None);
    if url
        .host_str()
        .is_some_and(|host| host.eq_ignore_ascii_case("pbs.twimg.com"))
    {
        url.set_query(None);
    }
    url.into()
}

fn guess_extension(raw: &str, kind: &str) -> String {
    if let Ok(url) = Url::parse(raw) {
        for (k, v) in url.query_pairs() {
            if k == "format" && !v.is_empty() {
                return v.to_ascii_lowercase();
            }
        }
        if let Some(ext) = routing::suffix(&url) {
            return ext;
        }
    }
    if kind == "video" {
        "mp4".to_owned()
    } else {
        "jpg".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_photos_and_highest_bitrate_video_with_dedup() {
        let sample = serde_json::json!({
            "props": {
                "pageProps": {
                    "timeline": {
                        "entries": [
                            {
                                "content": {
                                    "tweet": {
                                        "user": {
                                            "name": "Sample Creator",
                                            "screen_name": "sample_user"
                                        },
                                        "extended_entities": {
                                            "media": [
                                                {
                                                    "type": "photo",
                                                    "media_url_https": "https://pbs.twimg.com/media/ABC123.jpg"
                                                },
                                                {
                                                    "type": "video",
                                                    "video_info": {
                                                        "variants": [
                                                            {
                                                                "content_type": "application/x-mpegURL",
                                                                "url": "https://video.twimg.com/ext_tw_video/1/pl/master.m3u8"
                                                            },
                                                            {
                                                                "bitrate": 256000,
                                                                "content_type": "video/mp4",
                                                                "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/320x180/low.mp4"
                                                            },
                                                            {
                                                                "bitrate": 2176000,
                                                                "content_type": "video/mp4",
                                                                "url": "https://video.twimg.com/ext_tw_video/1/pu/vid/1280x720/high.mp4"
                                                            }
                                                        ]
                                                    }
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        ]
                    }
                }
            }
        });

        let mut collector = MediaCollector::new("sample_user", "https://x.com/sample_user");
        collector.collect_json(&sample);
        // Duplicate image with different size query should be deduplicated.
        collector.add_raw_url("https://pbs.twimg.com/media/ABC123.jpg?name=small");

        assert_eq!(collector.display_name.as_deref(), Some("Sample Creator"));
        assert_eq!(collector.resources.len(), 2);
        assert_eq!(
            collector.resources[0].url,
            "https://pbs.twimg.com/media/ABC123.jpg?name=orig"
        );
        assert_eq!(collector.resources[0].kind, "image");
        assert!(collector.resources[0].selected);
        assert_eq!(
            collector.resources[1].url,
            "https://video.twimg.com/ext_tw_video/1/pu/vid/1280x720/high.mp4"
        );
        assert_eq!(collector.resources[1].kind, "video");
        assert!(collector.resources[1].selected);
    }

    #[test]
    fn extracts_bottom_cursor_from_graphql_response() {
        let nested = serde_json::json!({
            "data": {
                "user": {
                    "result": {
                        "timeline_v2": {
                            "timeline": {
                                "instructions": [
                                    {
                                        "type": "TimelineAddEntries",
                                        "entries": [
                                            {
                                                "entryId": "cursor-top-123",
                                                "content": { "value": "TOP_CURSOR" }
                                            },
                                            {
                                                "entryId": "cursor-bottom-456",
                                                "content": { "value": "BOTTOM_CURSOR_TOKEN" }
                                            }
                                        ]
                                    }
                                ]
                            }
                        }
                    }
                }
            }
        });
        assert_eq!(
            extract_bottom_cursor(&nested).as_deref(),
            Some("BOTTOM_CURSOR_TOKEN")
        );

        let direct_value = serde_json::json!({
            "entries": [
                {
                    "entryId": "cursor-bottom-789",
                    "value": "DIRECT_CURSOR_TOKEN"
                }
            ]
        });
        assert_eq!(
            extract_bottom_cursor(&direct_value).as_deref(),
            Some("DIRECT_CURSOR_TOKEN")
        );

        let missing = serde_json::json!({
            "entries": [
                { "entryId": "cursor-top-123", "content": { "value": "TOP_ONLY" } }
            ]
        });
        assert_eq!(extract_bottom_cursor(&missing), None);
    }

    #[test]
    fn updates_cursor_variable_in_graphql_url() {
        let initial_url = "https://x.com/i/api/graphql/abc123/UserMedia?variables=%7B%22userId%22%3A%2242%22%2C%22count%22%3A20%7D&features=%7B%22rweb_video_screen_enabled%22%3Atrue%7D";
        let updated = with_cursor_variable(initial_url, "CURSOR_PAGE_2").unwrap();
        let parsed = Url::parse(&updated).unwrap();
        let mut vars_raw = None;
        let mut features_raw = None;
        for (k, v) in parsed.query_pairs() {
            if k == "variables" {
                vars_raw = Some(v.into_owned());
            } else if k == "features" {
                features_raw = Some(v.into_owned());
            }
        }
        let vars: Value = serde_json::from_str(vars_raw.as_deref().unwrap()).unwrap();
        assert_eq!(vars["userId"], "42");
        assert_eq!(vars["count"], 20);
        assert_eq!(vars["cursor"], "CURSOR_PAGE_2");
        assert_eq!(
            features_raw.as_deref(),
            Some("{\"rweb_video_screen_enabled\":true}")
        );

        // Updating an already-present cursor should overwrite it cleanly.
        let updated_again = with_cursor_variable(&updated, "CURSOR_PAGE_3").unwrap();
        let parsed_again = Url::parse(&updated_again).unwrap();
        let vars_again_raw = parsed_again
            .query_pairs()
            .find(|(k, _)| k == "variables")
            .map(|(_, v)| v.into_owned())
            .unwrap();
        let vars_again: Value = serde_json::from_str(&vars_again_raw).unwrap();
        assert_eq!(vars_again["cursor"], "CURSOR_PAGE_3");
    }
}
