use std::{collections::HashSet, time::Duration};

use serde_json::Value;
use url::Url;

use crate::{
    model::{Config, PageManifest, PageResource},
    page_resources::{Category, Focus},
    routing::{self, PixivTarget},
};

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const PIXIV_REFERER: &str = "https://www.pixiv.net/";
const MAX_PIXIV_RESOURCES: usize = 500;
const MAX_USER_ILLUSTS: usize = 120;

pub fn discover(url: &str, config: &Config) -> Result<PageManifest, String> {
    let parsed = Url::parse(url).map_err(|_| "无效的 Pixiv 链接".to_owned())?;
    let target = routing::pixiv_target(&parsed)
        .ok_or_else(|| "未能识别 Pixiv 作品或画师链接".to_owned())?;
    let client = build_client(config)?;

    match target {
        PixivTarget::Artwork(pid) => discover_artwork(&client, &pid),
        PixivTarget::User(uid) => discover_user(&client, &uid),
    }
}

fn build_client(config: &Config) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(DESKTOP_UA);
    if !config.proxy.is_empty() {
        let proxy = reqwest::Proxy::all(&config.proxy).map_err(|err| err.to_string())?;
        builder = builder.proxy(proxy);
    }
    builder.build().map_err(|err| err.to_string())
}

fn fetch_json(client: &reqwest::blocking::Client, endpoint: &str) -> Result<Value, String> {
    let response = client
        .get(endpoint)
        .header("Referer", PIXIV_REFERER)
        .header("Accept", "application/json")
        .send()
        .map_err(|err| format!("请求 Pixiv 接口失败：{err}"))?;
    if !response.status().is_success() {
        return Err(format!("Pixiv 接口返回 HTTP {}", response.status().as_u16()));
    }
    let text = response
        .text()
        .map_err(|err| format!("读取 Pixiv 响应失败：{err}"))?;
    serde_json::from_str::<Value>(&text).map_err(|err| format!("解析 Pixiv 响应失败：{err}"))
}

fn discover_artwork(client: &reqwest::blocking::Client, pid: &str) -> Result<PageManifest, String> {
    let meta = fetch_json(client, &format!("https://www.pixiv.net/ajax/illust/{pid}")).ok();
    let title = meta
        .as_ref()
        .and_then(|v| v["body"]["illustTitle"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|t| format!("{t} ({pid})"))
        .unwrap_or_else(|| format!("Pixiv {pid}"));

    let pages_json = fetch_json(
        client,
        &format!("https://www.pixiv.net/ajax/illust/{pid}/pages"),
    )?;
    let urls = parse_illust_pages(&pages_json);
    if urls.is_empty() {
        return Err(format!("未从 Pixiv 作品 {pid} 提取到原图（可能需要登录或代理）"));
    }

    let resources = build_resources(&urls, pid);
    let primary_count = resources.len();
    Ok(PageManifest {
        focus: Focus::Auto,
        primary_count,
        title: title.clone(),
        folder: Some(safe_folder_name(&title, pid)),
        resources,
        truncated: false,
    })
}

fn discover_user(client: &reqwest::blocking::Client, uid: &str) -> Result<PageManifest, String> {
    let user_meta = fetch_json(client, &format!("https://www.pixiv.net/ajax/user/{uid}")).ok();
    let user_name = user_meta
        .as_ref()
        .and_then(|v| v["body"]["name"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let profile_all = fetch_json(
        client,
        &format!("https://www.pixiv.net/ajax/user/{uid}/profile/all"),
    )?;
    let mut pids = parse_user_illust_ids(&profile_all);
    if pids.is_empty() {
        return Err(format!("未从 Pixiv 画师 {uid} 主页获取到作品列表"));
    }
    // Sort newest (highest numeric PID) first and cap to avoid excessive requests.
    pids.sort_by(|a, b| {
        b.parse::<u64>()
            .unwrap_or(0)
            .cmp(&a.parse::<u64>().unwrap_or(0))
    });
    let truncated_pids = pids.len() > MAX_USER_ILLUSTS;
    pids.truncate(MAX_USER_ILLUSTS);

    let mut resources = Vec::new();
    let mut seen = HashSet::new();
    let mut truncated = truncated_pids;

    for batch in pids.chunks(4) {
        if resources.len() >= MAX_PIXIV_RESOURCES {
            truncated = true;
            break;
        }
        let fetched: Vec<(String, Vec<String>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = batch
                .iter()
                .map(|pid| {
                    scope.spawn(move || {
                        let urls = fetch_json(
                            client,
                            &format!("https://www.pixiv.net/ajax/illust/{pid}/pages"),
                        )
                        .map(|json| parse_illust_pages(&json))
                        .unwrap_or_default();
                        (pid.clone(), urls)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .collect()
        });
        for (pid, urls) in fetched {
            for item in build_resources(&urls, &pid) {
                if !seen.insert(item.url.clone()) {
                    continue;
                }
                if resources.len() >= MAX_PIXIV_RESOURCES {
                    truncated = true;
                    break;
                }
                resources.push(item);
            }
        }
    }

    if resources.is_empty() {
        return Err(format!("未能提取 Pixiv 画师 {uid} 的原图，请检查代理或网络"));
    }

    let title = match user_name {
        Some(name) => format!("{name} (pixiv_{uid})"),
        None => format!("pixiv_{uid}"),
    };
    let primary_count = resources.len();
    Ok(PageManifest {
        focus: Focus::Auto,
        primary_count,
        title: title.clone(),
        folder: Some(safe_folder_name(&title, uid)),
        resources,
        truncated,
    })
}

fn parse_illust_pages(json: &Value) -> Vec<String> {
    let Some(items) = json.get("body").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|page| {
            page.get("urls")
                .and_then(|u| u.get("original").or_else(|| u.get("regular")))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect()
}

fn parse_user_illust_ids(json: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    let Some(body) = json.get("body") else {
        return ids;
    };
    for field in ["illusts", "manga"] {
        if let Some(map) = body.get(field).and_then(Value::as_object) {
            for key in map.keys() {
                if key.bytes().all(|b| b.is_ascii_digit()) && !ids.contains(key) {
                    ids.push(key.clone());
                }
            }
        }
    }
    ids
}

fn build_resources(urls: &[String], pid: &str) -> Vec<PageResource> {
    urls.iter()
        .enumerate()
        .map(|(idx, raw)| {
            let ext = Url::parse(raw)
                .ok()
                .and_then(|u| routing::suffix(&u))
                .unwrap_or_else(|| "jpg".to_owned());
            let name = format!("{pid}_p{idx}.{ext}");
            PageResource {
                category: Some(Category::Image),
                url: raw.clone(),
                name,
                kind: "image".to_owned(),
                referer: PIXIV_REFERER.to_owned(),
                selected: true,
            }
        })
        .collect()
}

fn safe_folder_name(title: &str, fallback_id: &str) -> String {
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
        format!("pixiv_{fallback_id}")
    } else {
        trimmed.chars().take(80).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pixiv_pages_and_user_illust_ids() {
        let pages = serde_json::json!({
            "error": false,
            "body": [
                { "urls": { "original": "https://i.pximg.net/img-original/img/2026/01/01/12345678_p0.png" } },
                { "urls": { "original": "https://i.pximg.net/img-original/img/2026/01/01/12345678_p1.jpg" } }
            ]
        });
        let urls = parse_illust_pages(&pages);
        assert_eq!(urls.len(), 2);
        let resources = build_resources(&urls, "12345678");
        assert_eq!(resources[0].name, "12345678_p0.png");
        assert_eq!(resources[0].referer, "https://www.pixiv.net/");
        assert_eq!(resources[1].name, "12345678_p1.jpg");

        let profile = serde_json::json!({
            "error": false,
            "body": {
                "illusts": { "111": null, "222": null },
                "manga": { "333": null }
            }
        });
        let ids = parse_user_illust_ids(&profile);
        assert_eq!(ids.len(), 3);
        assert!(ids.contains(&"111".to_owned()));
        assert!(ids.contains(&"333".to_owned()));
    }
}
