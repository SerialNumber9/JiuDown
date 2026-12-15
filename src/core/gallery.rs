use super::{BOT_UA, Event, MOBILE_UA, Resolved, TaskPatch, client, empty_patch};
use crate::{
    http_pool::{AimdConfig, AimdController, HttpClientOptions, is_throttle_error, shared_client},
    model::{Config, Level, Link},
};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::Sender,
    },
    thread,
    time::Duration,
};

pub(super) fn is_image_url(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    ["image/", ".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif"]
        .iter()
        .any(|marker| lower.contains(marker))
}

pub(super) fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.contains(&value) {
        values.push(value);
    }
}

fn pure_note_id(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if !is_douyin(&url) {
        return None;
    }
    let lower = url.path().to_ascii_lowercase();
    for kind in ["note", "slides"] {
        let needle = format!("/{kind}/");
        if let Some((_, rest)) = lower.split_once(&needle) {
            let id = rest
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>();
            if id.len() >= 6 {
                return Some(id);
            }
        }
    }
    None
}

fn is_douyin(url: &url::Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| {
            ["douyin.com", "iesdouyin.com"]
                .iter()
                .any(|domain| crate::routing::host_matches(host, domain))
        })
}

pub(super) fn note_ref(config: &Config, url: &str) -> Option<String> {
    if let Some(id) = pure_note_id(url) {
        return Some(id);
    }
    let parsed = url::Url::parse(url).ok()?;
    if !is_douyin(&parsed) {
        return None;
    }
    let http = client(config, false).ok()?;
    let mut location = url.to_owned();
    for _ in 0..3 {
        let response = http
            .get(&location)
            .header("User-Agent", MOBILE_UA)
            .send()
            .ok()?;
        let next = response
            .headers()
            .get(reqwest::header::LOCATION)?
            .to_str()
            .ok()?;
        let next = url::Url::parse(&location).ok()?.join(next).ok()?;
        if !is_douyin(&next) {
            return None;
        }
        if let Some(id) = pure_note_id(next.as_str()) {
            return Some(id);
        }
        location = next.into();
    }
    None
}

fn note_page(
    http: &reqwest::blocking::Client,
    aweme_id: &str,
    mobile: bool,
) -> Result<String, String> {
    if mobile {
        let _ = http
            .get("https://www.iesdouyin.com/")
            .header("User-Agent", MOBILE_UA)
            .send();
    }
    http.get(format!("https://www.iesdouyin.com/share/note/{aweme_id}/"))
        .header("User-Agent", if mobile { MOBILE_UA } else { BOT_UA })
        .header("Referer", "https://www.douyin.com/")
        .send()
        .map_err(|error| error.to_string())?
        .error_for_status()
        .map_err(|error| error.to_string())?
        .text()
        .map_err(|error| error.to_string())
}

pub(super) fn note_probe(aweme_id: &str, config: &Config) -> Result<Resolved, String> {
    let http = client(config, true)?;
    let mut images: Vec<Vec<String>> = Vec::new();
    let mut title = String::new();
    for mobile in [true, false] {
        let Ok(html) = note_page(&http, aweme_id, mobile) else {
            continue;
        };
        if mobile {
            if let Some(data) = router_data(&html)
                && let Some(item) = router_item(&data)
            {
                if title.is_empty() {
                    title = item["desc"].as_str().unwrap_or("").trim().to_owned();
                }
                if let Some(list) = item["images"].as_array() {
                    for (index, entry) in list.iter().enumerate() {
                        let mut candidates = Vec::new();
                        for field in ["url_list", "download_url_list"] {
                            if let Some(urls) = entry[field].as_array() {
                                for value in urls.iter().filter_map(Value::as_str) {
                                    push_unique(&mut candidates, value.to_owned());
                                }
                            }
                        }
                        candidates
                            .sort_by_key(|value| !value.to_ascii_lowercase().contains(".jpeg"));
                        if index >= images.len() {
                            images.push(candidates);
                        } else {
                            for candidate in candidates {
                                push_unique(&mut images[index], candidate);
                            }
                        }
                    }
                }
            }
        } else {
            for block in script_blocks(&html, "application/ld+json") {
                let Ok(data) = serde_json::from_str::<Value>(&html_unescape(&block)) else {
                    continue;
                };
                let Some(list) = data["image"].as_array() else {
                    continue;
                };
                let urls: Vec<String> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                if urls.is_empty() {
                    continue;
                }
                if title.is_empty() {
                    title = data["headline"].as_str().unwrap_or("").trim().to_owned();
                }
                for (index, candidate) in urls.into_iter().enumerate() {
                    if index >= images.len() {
                        images.push(vec![candidate]);
                    } else {
                        push_unique(&mut images[index], candidate);
                    }
                }
            }
        }
    }
    images.retain(|group| !group.is_empty());
    if images.is_empty() {
        return Err("没有取到图集，稍后重试".to_owned());
    }
    Ok(Resolved {
        media_backend: Default::default(),
        title: if title.is_empty() {
            "图集".to_owned()
        } else {
            title
        },
        levels: vec![Level {
            label: "原图".to_owned(),
            selector: String::new(),
            height: 0,
        }],
        images,
    })
}

fn router_data(html: &str) -> Option<Value> {
    let start = html.find("_ROUTER_DATA")?;
    let brace = html[start..].find('{')? + start;
    let end = html[brace..].find("</script>")? + brace;
    let text = html[brace..end].trim().trim_end_matches(';').trim();
    serde_json::from_str(text).ok()
}

fn router_item(data: &Value) -> Option<&Value> {
    data["loaderData"]
        .as_object()?
        .values()
        .find_map(|page| page["videoInfoRes"]["item_list"].as_array())
        .and_then(|items| items.first())
}

fn script_blocks(html: &str, marker: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(marker) {
        let Some(open) = rest[start..].find('>').map(|offset| start + offset + 1) else {
            break;
        };
        let Some(close) = rest[open..].find("</script>").map(|offset| open + offset) else {
            break;
        };
        blocks.push(rest[open..close].to_owned());
        rest = &rest[close + 9..];
    }
    blocks
}

fn html_unescape(text: &str) -> String {
    text.replace("\\u002F", "/")
        .replace("\\/", "/")
        .replace("&quot;", "\"")
}

pub(super) fn download_note(
    id: &str,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let out_dir = Path::new(&config.download_dir).join(safe_name(&link.title));
    fs::create_dir_all(&out_dir).map_err(|error| error.to_string())?;
    let total = link.images.len();
    if total == 0 {
        return Ok(out_dir);
    }

    let http = shared_client(
        config,
        HttpClientOptions {
            timeout: Duration::from_secs(120),
            max_redirects: 10,
            referer: true,
            cookie_store: false,
            user_agent: Some(BOT_UA),
            ..Default::default()
        },
    )?;
    let width = total.to_string().len().max(2);
    let controller = AimdController::new(AimdConfig {
        min_concurrency: 1,
        max_concurrency: total.min(8).max(1),
        initial_concurrency: total.min(4).max(1),
        ..Default::default()
    });
    let completed = AtomicUsize::new(0);
    let aborted = AtomicBool::new(false);
    let first_error: Mutex<Option<String>> = Mutex::new(None);
    let next_index = AtomicUsize::new(0);
    let worker_count = total.min(8).max(1);

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let http = &http;
            let out_dir = &out_dir;
            let controller = &controller;
            let completed = &completed;
            let aborted = &aborted;
            let first_error = &first_error;
            let next_index = &next_index;
            scope.spawn(move || {
                while !aborted.load(Ordering::Relaxed) {
                    let index = next_index.fetch_add(1, Ordering::Relaxed);
                    if index >= total {
                        break;
                    }
                    let candidates = &link.images[index];
                    let staged =
                        out_dir.join(format!("{:0width$}.part", index + 1, width = width));
                    let mut saved = false;
                    let mut io_error: Option<String> = None;

                    for round in 0..3 {
                        if aborted.load(Ordering::Relaxed) {
                            break;
                        }
                        if round > 0 {
                            thread::sleep(Duration::from_millis(800 * round as u64));
                        }
                        for candidate in candidates {
                            if aborted.load(Ordering::Relaxed) {
                                break;
                            }
                            let _permit = controller.acquire();
                            match fetch_image(http, candidate) {
                                Ok(bytes) => {
                                    controller.on_success();
                                    let extension = image_ext(&bytes, candidate);
                                    if let Err(error) = fs::write(&staged, &bytes)
                                        .and_then(|()| {
                                            fs::rename(
                                                &staged,
                                                out_dir.join(format!(
                                                    "{:0width$}.{}",
                                                    index + 1,
                                                    extension,
                                                    width = width
                                                )),
                                            )
                                        })
                                    {
                                        io_error = Some(error.to_string());
                                        break;
                                    }
                                    saved = true;
                                    break;
                                }
                                Err(error) => {
                                    if error.throttled {
                                        let _ = controller.on_throttle();
                                    }
                                }
                            }
                        }
                        if saved || io_error.is_some() {
                            break;
                        }
                    }

                    if !saved {
                        let _ = fs::remove_file(&staged);
                        if !aborted.swap(true, Ordering::SeqCst) {
                            let message = io_error
                                .unwrap_or_else(|| format!("第 {}/{} 张失败", index + 1, total));
                            if let Ok(mut guard) = first_error.lock() {
                                *guard = Some(message);
                            }
                        }
                        break;
                    }

                    let done = completed.fetch_add(1, Ordering::SeqCst) + 1;
                    let _ = tx.send(Event::Progress(
                        id.to_owned(),
                        TaskPatch {
                            progress: Some(done as f32 / total as f32),
                            size: Some(format!("{done}/{total}")),
                            ..empty_patch()
                        },
                    ));
                }
            });
        }
    });

    if let Some(error) = first_error
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
    {
        return Err(error);
    }
    Ok(out_dir)
}

struct ImageFetchError {
    throttled: bool,
}

fn fetch_image(http: &reqwest::blocking::Client, url: &str) -> Result<Vec<u8>, ImageFetchError> {
    let mut response = http
        .get(url)
        .header("Referer", "https://www.douyin.com/")
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| ImageFetchError {
            throttled: is_throttle_error(&error),
        })?;
    let mut bytes = Vec::new();
    response
        .read_to_end(&mut bytes)
        .map_err(|_| ImageFetchError { throttled: false })?;
    if image_ext(&bytes, url) == "bin" || bytes.len() < 1024 {
        return Err(ImageFetchError { throttled: false });
    }
    Ok(bytes)
}

fn image_ext(bytes: &[u8], url: &str) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if bytes.starts_with(b"\x89PNG") {
        "png"
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else if url.to_ascii_lowercase().contains(".jpeg")
        || url.to_ascii_lowercase().contains(".jpg")
    {
        "jpg"
    } else if url.to_ascii_lowercase().contains(".png") {
        "png"
    } else if url.to_ascii_lowercase().contains(".webp") {
        "webp"
    } else {
        "bin"
    }
}

fn safe_name(name: &str) -> String {
    let collapsed = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut safe: String = collapsed
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    while safe.ends_with(' ') || safe.ends_with('.') {
        safe.pop();
    }
    if safe.is_empty() {
        return "图集".to_owned();
    }
    let upper = safe.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
    {
        safe.insert(0, '_');
    }
    let mut truncated: String = safe.chars().take(80).collect();
    while truncated.ends_with([' ', '.']) {
        truncated.pop();
    }
    if truncated.is_empty() {
        "图集".to_owned()
    } else {
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_name_is_valid_windows_directory_name() {
        let title = "Midjourney V8.2出图分享✨。我这次出的图融合了一些耳廓狐的元素，东方幻想风格。\n需要原图关注后私信我，这边看到之后回关发原图，抖上面发图功能需要互相关注～\n喜欢的话，可以给咱点点赞或者收藏关注嘛😘，可以的话这边会一直更新下去～\n#AIGC  #midjourney  #文生图#狐耳少女 #提示词";
        let name = safe_name(title);
        assert!(!name.contains('\n'));
        assert!(!name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        }));
        assert!(!name.ends_with([' ', '.']));
        let root = std::env::temp_dir().join(format!("jiudown-name-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        fs::create_dir(root.join(&name)).expect("create album directory");
        fs::remove_dir_all(&root).expect("cleanup");

        assert_eq!(safe_name("  "), "图集");
        assert_eq!(safe_name("CON"), "_CON");
        assert_eq!(safe_name("lpt9 "), "_lpt9");
        let long = "第12集：日系青春胶片风格 ".repeat(20);
        let short = safe_name(&long);
        assert_eq!(short.chars().count(), 80);
        assert!(!short.ends_with([' ', '.']));
        let root = std::env::temp_dir().join(format!("jiudown-long-name-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).expect("temp root");
        fs::create_dir(root.join(&short)).expect("create long album directory");
        fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn note_router_and_ld_json_merge() {
        let item = serde_json::json!({
            "desc": "标题",
            "images": [{"url_list": ["https://example.com/a.jpeg", "https://example.com/a.webp"]}]
        });
        let router = serde_json::json!({
            "loaderData": {"page": {"videoInfoRes": {"item_list": [item]}}}
        });
        let html = format!(
            "<script>_ROUTER_DATA = {};</script><script type=\"application/ld+json\">{}</script>",
            router,
            serde_json::json!({
                "headline": "标题",
                "image": ["https://example.com/b.webp"]
            })
        );
        let parsed = router_data(&html).expect("router data");
        let parsed_item = router_item(&parsed).expect("item");
        assert_eq!(parsed_item["desc"], "标题");
        let blocks = script_blocks(&html, "application/ld+json");
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            pure_note_id("https://www.douyin.com/note/1234567890"),
            Some("1234567890".to_owned())
        );
        assert_eq!(
            image_ext(b"\x89PNG\r\n\x1a\n", "https://example.com/a"),
            "png"
        );
    }
}
