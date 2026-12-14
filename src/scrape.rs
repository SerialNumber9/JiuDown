use std::{collections::HashMap, path::Path, time::Duration};

use serde::Deserialize;

use crate::{
    model::{Config, PageManifest, PageResource},
    paths, process,
    resource_type::{http_url, observed_kind},
    runtime,
    static_page::{self, MAX_PAGE_BYTES, MAX_RESOURCES, Scan},
};

const WORKER: &str = "jiudown-scrape.exe";
const CAPTURE_PROTOCOL: &str = "capture-v1";
const MAX_RESPONSES: usize = 1000;

#[derive(Deserialize)]
struct ObservedResponse {
    url: String,
    mime: String,
    attachment: bool,
    referer: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WorkerReply {
    protocol: Option<String>,
    error: Option<String>,
    url: Option<String>,
    html: Option<String>,
    responses: Vec<ObservedResponse>,
    truncated: bool,
    title: String,
    resources: Vec<PageResource>,
}

pub fn available() -> bool {
    runtime::available(&paths::bin().join(WORKER))
}

pub fn discover(
    url: &str,
    config: &Config,
    scanned: Result<Scan, String>,
) -> Result<PageManifest, String> {
    discover_with(url, config, scanned, &paths::bin().join(WORKER))
}

fn discover_with(
    url: &str,
    config: &Config,
    scanned: Result<Scan, String>,
    worker: &Path,
) -> Result<PageManifest, String> {
    let static_page = match scanned {
        Ok(Scan::Feed(page)) if page.resources.is_empty() => {
            return Err("订阅中没有可下载的附件".to_owned());
        }
        Ok(Scan::Feed(page)) => return Ok(page),
        Ok(Scan::Resources(page)) => Ok(page),
        Ok(Scan::Empty) => Err(if config.web_scraping.dynamic {
            "网页中未发现可下载资源"
        } else {
            "未发现静态资源，可在「设置 → 网页抓取」启用动态网页抓取"
        }
        .to_owned()),
        Ok(_) => return Err("该地址直接返回文件，没有网页资源列表".to_owned()),
        Err(error) => Err(error),
    };
    if config.scrape_with_scrapling && runtime::available(worker) {
        return combine(probe_with(worker, url, config), static_page);
    }
    if !config.web_scraping.dynamic {
        return static_page;
    }
    let rendered = crate::dynamic_page::probe(url, config).or_else(|native_error| {
        if runtime::available(worker) {
            probe_with(worker, url, config)
                .map_err(|fallback| format!("{native_error}\nScrapling：{fallback}"))
        } else {
            Err(native_error)
        }
    });
    combine(rendered, static_page)
}

fn combine(
    primary: Result<PageManifest, String>,
    static_page: Result<PageManifest, String>,
) -> Result<PageManifest, String> {
    match (primary, static_page) {
        (Ok(mut page), Ok(static_page)) => {
            if page.focus == crate::page_resources::Focus::Auto {
                page.focus = static_page.focus;
            }
            let mut seen: HashMap<_, _> = page
                .resources
                .iter()
                .enumerate()
                .map(|(index, item)| (item.url.clone(), index))
                .collect();
            page.truncated |= static_page.truncated;
            for item in static_page.resources {
                if let Some(&index) = seen.get(&item.url) {
                    let existing = &mut page.resources[index];
                    if existing.kind == item.kind && existing.category.is_none() {
                        existing.category = item.category;
                    }
                } else if page.resources.len() == MAX_RESOURCES {
                    page.truncated = true;
                } else {
                    seen.insert(item.url.clone(), page.resources.len());
                    page.resources.push(item);
                }
            }
            Ok(page)
        }
        (Ok(page), _) | (_, Ok(page)) => Ok(page),
        (Err(error), _) => Err(error),
    }
}

fn probe_with(executable: &Path, url: &str, config: &Config) -> Result<PageManifest, String> {
    let request = serde_json::json!({
        "protocol": CAPTURE_PROTOCOL, "url": url, "proxy": config.proxy, "dynamic": config.web_scraping.dynamic,
    });
    let mut input = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
    input.push(b'\n');
    let output = process::capture(
        process::command(&runtime::prepare(executable)?),
        Some(input),
        Duration::from_secs(75),
        32 * 1024 * 1024,
    )?;
    let reply: WorkerReply = serde_json::from_slice(&output.stdout)
        .map_err(|_| "动态抓取组件返回无效数据".to_owned())?;
    if let Some(error) = reply.error {
        return Err(error);
    }
    if !output.status.success() {
        return Err("动态抓取组件异常退出".to_owned());
    }
    let mut manifest = match reply.protocol.as_deref() {
        Some(CAPTURE_PROTOCOL) => {
            let url = reply
                .url
                .as_deref()
                .and_then(http_url)
                .ok_or("抓取组件返回的最终网页地址无效")?;
            let html = reply
                .html
                .as_deref()
                .filter(|html| html.len() <= MAX_PAGE_BYTES)
                .ok_or("抓取组件返回的网页正文为空或过大")?;
            let network = reply
                .responses
                .iter()
                .take(MAX_RESPONSES)
                .filter_map(|response| {
                    let address = http_url(&response.url)?;
                    let kind = observed_kind(&address, &response.mime, response.attachment)?;
                    Some((response.url.as_str(), kind, Some(response.referer.as_str())))
                });
            let mut page = static_page::extract_with_network(&url, html, network);
            page.truncated |= reply.truncated || reply.responses.len() > MAX_RESPONSES;
            page
        }
        None => PageManifest {
            title: reply.title,
            resources: reply.resources,
            truncated: reply.truncated,
            ..Default::default()
        },
        Some(_) => return Err("抓取组件使用了未知的数据格式".to_owned()),
    };
    if manifest.resources.is_empty() {
        return Err("网页没有可下载的资源".to_owned());
    }
    if manifest.resources.len() > MAX_RESOURCES {
        manifest.resources.truncate(MAX_RESOURCES);
        manifest.truncated = true;
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a packaged worker and a local browser fixture"]
    fn packaged_worker_works_under_process_supervision() {
        let executable = std::env::var_os("JIUDOWN_CAPTURE_WORKER").unwrap();
        let url = std::env::var("JIUDOWN_CAPTURE_URL").unwrap();
        let mut config = Config {
            scrape_with_scrapling: true,
            ..Config::default()
        };
        config.web_scraping.dynamic = std::env::var_os("JIUDOWN_CAPTURE_DYNAMIC").is_some();
        // An empty native scan requires the selected worker to produce the result.
        let page = discover_with(&url, &config, Ok(Scan::Empty), Path::new(&executable));
        if let Ok(reason) = std::env::var("JIUDOWN_CAPTURE_EXPECT_ERROR") {
            assert!(page.err().is_some_and(|error| error.contains(&reason)));
            return;
        }
        let page = page.unwrap();
        if let Ok(folder) = std::env::var("JIUDOWN_CAPTURE_DOWNLOAD") {
            let selected = page.resources.first().unwrap().clone();
            let mut link = crate::model::Link::new(selected.url.clone(), 0);
            link.page_resource = Some(selected);
            config.download_dir = folder;
            let (tx, _rx) = std::sync::mpsc::channel();
            let path = crate::http_asset::download(&link.id, &link, &config, &tx).unwrap();
            assert!(path.is_file());
        }
        println!("JIUDOWN_MANIFEST {}", serde_json::to_string(&page).unwrap());
    }
}
