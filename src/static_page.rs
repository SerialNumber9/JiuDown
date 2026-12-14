use std::{collections::HashMap, io::Read, time::Duration};

use scraper::{ElementRef, Html, Selector};
use serde_json::Value;
use url::Url;

use crate::{
    http_asset,
    model::{Config, Link, PageManifest, PageResource},
    page_resources::{Category, Focus},
    resource_type::{declared_kind, http_url},
    routing,
};

mod feed;

pub(crate) const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_RESOURCES: usize = 500;

pub enum Scan {
    Resources(PageManifest),
    Feed(PageManifest),
    Empty,
    Asset(http_asset::Inspection),
}

pub fn scan(link: &Link, config: &Config) -> Result<Scan, String> {
    let client = http_asset::client(config, Duration::from_secs(18))?;
    let mut response = http_asset::with_referer(client.get(&link.url), link)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| format!("网页请求失败：{}", error.without_url()))?;
    let length = response.content_length();
    let (mut inspection, mut bytes) = http_asset::inspect_response(&mut response)?;
    let is_feed = inspection.representation == http_asset::Representation::Feed;
    if !is_feed && inspection.representation != http_asset::Representation::Unknown {
        return Ok(Scan::Asset(inspection));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let encoding = content_type.split(';').skip(1).find_map(|parameter| {
        let (name, value) = parameter.trim().split_once('=')?;
        name.eq_ignore_ascii_case("charset")
            .then(|| value.trim_matches([' ', '"', '\'']))
            .and_then(|value| encoding_rs::Encoding::for_label(value.as_bytes()))
    });
    let url = response.url().clone();
    if length.is_some_and(|len| len > MAX_PAGE_BYTES as u64) {
        return scan_too_large(inspection);
    }
    let remaining = MAX_PAGE_BYTES + 1 - bytes.len();
    response
        .take(remaining as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_PAGE_BYTES {
        return scan_too_large(inspection);
    }
    if is_feed {
        return match feed::extract(&url, &bytes, encoding) {
            Ok(manifest) => Ok(Scan::Feed(manifest)),
            Err(_) if inspection.fallback_file => {
                inspection.representation = http_asset::Representation::File;
                Ok(Scan::Asset(inspection))
            }
            Err(error) => Err(error),
        };
    }
    let encoding = encoding
        .or_else(|| {
            let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
            let head = Html::parse_fragment(&prefix);
            head.select(&selector("meta[charset]"))
                .find_map(|meta| encoding_rs::Encoding::for_label(meta.attr("charset")?.as_bytes()))
        })
        .unwrap_or(encoding_rs::UTF_8);
    let (html, _, _) = encoding.decode(&bytes);
    let manifest = extract(&url, &html);
    if manifest.resources.is_empty() {
        Ok(Scan::Empty)
    } else {
        Ok(Scan::Resources(manifest))
    }
}

fn scan_too_large(mut inspection: http_asset::Inspection) -> Result<Scan, String> {
    if inspection.fallback_file {
        inspection.representation = http_asset::Representation::File;
        return Ok(Scan::Asset(inspection));
    }
    Err("响应超过静态解析的 4 MiB 上限".to_owned())
}

fn selector(css: &str) -> Selector {
    Selector::parse(css).expect("built-in selector")
}

fn text(value: impl AsRef<str>, limit: usize) -> String {
    value
        .as_ref()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

struct Discovery {
    base: Url,
    page: Url,
    seen: HashMap<String, usize>,
    resources: Vec<PageResource>,
    truncated: bool,
}

impl Discovery {
    fn new(page: &Url, base: Url) -> Self {
        let mut page = page.clone();
        page.set_fragment(None);
        Self {
            base,
            page,
            seen: HashMap::new(),
            resources: Vec::new(),
            truncated: false,
        }
    }

    fn finish(self, title: String) -> PageManifest {
        PageManifest {
            title,
            resources: self.resources,
            truncated: self.truncated,
            ..Default::default()
        }
    }

    fn add(&mut self, raw: &str, hint: Option<&str>, label: &str) {
        self.insert(raw, hint, label, None);
    }

    fn insert(&mut self, raw: &str, hint: Option<&str>, label: &str, source: Option<&Url>) {
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with('#') || raw.len() > 16_384 || self.truncated {
            return;
        }
        let Ok(mut url) = self.base.join(raw) else {
            return;
        };
        let detail = hint.and_then(Category::detail);
        let hint = detail.map(Category::route).or(hint);
        let kind = match url.scheme() {
            "magnet" => "magnet",
            "http" | "https" if url.username().is_empty() && url.password().is_none() => {
                url.set_fragment(None);
                let declared = routing::kind(&url);
                let kind = if source.is_some() {
                    hint.or(declared)
                } else {
                    declared.or(hint)
                };
                let Some(kind) = kind else {
                    return;
                };
                kind
            }
            _ => return,
        };
        if url.as_str().len() > 16_384 {
            return;
        }
        let detail = detail.filter(|c| c.route() == kind);
        if let Some(&index) = self.seen.get(url.as_str()) {
            let resource = &mut self.resources[index];
            if let Some(source) = source {
                resource.kind = kind.to_owned();
                resource.referer = source.as_str().to_owned();
                resource.category = detail.or(resource.category.filter(|c| c.route() == kind));
            } else if resource.kind == kind && detail.is_some() {
                resource.category = detail;
            }
            return;
        }
        if self.resources.len() == MAX_RESOURCES {
            self.truncated = true;
            return;
        }
        let label = text(label, 180);
        let name = if label.is_empty() {
            url.path_segments()
                .and_then(Iterator::last)
                .filter(|name| !name.is_empty())
                .unwrap_or(if kind == "magnet" {
                    "磁力链"
                } else {
                    "资源"
                })
                .chars()
                .take(180)
                .collect()
        } else {
            label
        };
        self.seen
            .insert(url.as_str().to_owned(), self.resources.len());
        self.resources.push(PageResource {
            category: detail,
            url: url.into(),
            name,
            kind: kind.to_owned(),
            referer: source.unwrap_or(&self.page).as_str().to_owned(),
            selected: true,
        });
    }

    fn structured(&mut self, value: &Value, hint: Option<&str>, depth: u8) {
        if depth >= 16 || self.truncated {
            return;
        }
        match value {
            Value::Object(fields) => {
                let hint = fields
                    .get("@type")
                    .and_then(Value::as_str)
                    .and_then(|kind| match kind {
                        "VideoObject" => Some("video"),
                        "AudioObject" => Some("audio"),
                        "ImageObject" => Some("image"),
                        _ => None,
                    })
                    .or(hint);
                for (key, child) in fields {
                    let kind = match key.as_str() {
                        "image" => Some("image"),
                        "thumbnailUrl" => Some("cover"),
                        "downloadUrl" => Some("file"),
                        "contentUrl" => hint,
                        _ => None,
                    };
                    if matches!(
                        key.as_str(),
                        "image" | "thumbnailUrl" | "downloadUrl" | "contentUrl"
                    ) {
                        match child {
                            Value::String(raw) => self.add(raw, kind, ""),
                            Value::Array(items) => {
                                for item in items.iter().take(MAX_RESOURCES) {
                                    if let Some(raw) = item.as_str() {
                                        self.add(raw, kind, "");
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    self.structured(child, kind, depth + 1);
                }
            }
            Value::Array(items) => {
                for item in items.iter().take(MAX_RESOURCES) {
                    self.structured(item, hint, depth + 1);
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn extract(url: &Url, html: &str) -> PageManifest {
    extract_with_network(url, html, std::iter::empty())
}

pub(crate) fn extract_with_network<'a>(
    url: &Url,
    html: &str,
    network: impl IntoIterator<Item = (&'a str, &'static str, Option<&'a str>)>,
) -> PageManifest {
    let doc = Html::parse_document(html);
    let base = doc
        .select(&selector("base[href]"))
        .next()
        .and_then(|tag| url.join(tag.attr("href")?).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or_else(|| url.clone());
    let title = doc
        .select(&selector("title"))
        .next()
        .map(|tag| text(tag.text().collect::<String>(), 200))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| url.host_str().unwrap_or("网页资源").to_owned());
    let mut output = Discovery::new(url, base);
    let mut focus = Focus::Auto;
    let selectors = selector(
        "a[href], img, video, audio, source, track[src], iframe[src], embed[src], object[data], link[href], meta[content], script[type='application/ld+json']",
    );
    for tag in doc.select(&selectors) {
        if output.truncated {
            break;
        }
        match tag.value().name() {
            "a" => {
                let label = tag
                    .attr("download")
                    .filter(|label| !label.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| tag.text().collect::<String>());
                output.add(
                    tag.attr("href").unwrap_or(""),
                    tag.attr("type")
                        .and_then(declared_kind)
                        .or_else(|| tag.attr("download").map(|_| "file")),
                    &label,
                );
            }
            "meta" => {
                let marker = tag
                    .attr("property")
                    .or_else(|| tag.attr("name"))
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let kind = match marker.as_str() {
                    "og:type" => {
                        let value = tag
                            .attr("content")
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase();
                        focus = match value.split('.').next() {
                            Some("video") => Focus::Media(Category::Video),
                            Some("music" | "audio" | "podcast") => Focus::Media(Category::Audio),
                            Some("image" | "photo") => Focus::Media(Category::Image),
                            _ => focus,
                        };
                        None
                    }
                    "og:image" | "og:image:url" | "og:image:secure_url" | "twitter:image" => {
                        Some("image")
                    }
                    "og:video"
                    | "og:video:url"
                    | "og:video:secure_url"
                    | "twitter:player:stream" => Some("video"),
                    "og:audio" | "og:audio:url" | "og:audio:secure_url" => Some("audio"),
                    _ => None,
                };
                if kind.is_some() {
                    output.add(tag.attr("content").unwrap_or(""), kind, "");
                }
            }
            "script" => {
                if let Ok(value) = serde_json::from_str::<Value>(&tag.text().collect::<String>()) {
                    output.structured(&value, None, 0);
                }
            }
            "iframe" | "embed" | "object" => {
                if tag.value().name() != "iframe" || tag.attr("srcdoc").is_none() {
                    let attribute = if tag.value().name() == "object" {
                        "data"
                    } else {
                        "src"
                    };
                    output.add(
                        tag.attr(attribute).unwrap_or(""),
                        tag.attr("type").and_then(declared_kind),
                        tag.attr("title").unwrap_or(""),
                    );
                }
            }
            "link" => {
                let rel = tag.attr("rel").unwrap_or("");
                let has_rel = |keyword: &str| {
                    rel.split_ascii_whitespace()
                        .any(|value| value.eq_ignore_ascii_case(keyword))
                };
                let mut kind = None;
                if has_rel("icon")
                    || has_rel("apple-touch-icon")
                    || has_rel("mask-icon")
                    || has_rel("apple-touch-icon-precomposed")
                {
                    kind = Some("icon");
                } else if has_rel("preload") {
                    let target = tag.attr("as").unwrap_or("").to_ascii_lowercase();
                    kind = match target.as_str() {
                        "image" => Some("image"),
                        "video" => Some("video"),
                        "audio" => Some("audio"),
                        "font" => Some("font"),
                        "track" => Some("subtitle"),
                        "fetch" => tag.attr("type").and_then(declared_kind),
                        _ => None,
                    };
                }
                if kind.is_some() {
                    output.add(tag.attr("href").unwrap_or(""), kind, "");
                }
            }
            _ => {
                let element = if tag.value().name() == "source" {
                    tag.parent()
                        .and_then(ElementRef::wrap)
                        .map(|parent| parent.value().name.local.to_string())
                } else {
                    Some(tag.value().name().to_owned())
                };
                let kind = match element.as_deref() {
                    Some("img" | "picture") => Some("image"),
                    Some("video") => Some("video"),
                    Some("audio") => Some("audio"),
                    Some("track") => Some("subtitle"),
                    _ => None,
                };
                for attr in ["data-original", "data-src", "src"] {
                    output.add(
                        tag.attr(attr).unwrap_or(""),
                        kind,
                        tag.attr("alt").or_else(|| tag.attr("label")).unwrap_or(""),
                    );
                }
                if let Some(srcset) = tag.attr("srcset").or_else(|| tag.attr("data-srcset"))
                    && let Some(raw) = srcset
                        .rsplit(',')
                        .next()
                        .and_then(|part| part.split_whitespace().next())
                {
                    output.add(raw, kind, "");
                }
                if let Some(poster) = tag.attr("poster") {
                    output.add(poster, Some("cover"), "");
                }
            }
        }
    }
    for (address, kind, referer) in network {
        if output.truncated {
            break;
        }
        let mut page = referer
            .and_then(http_url)
            .unwrap_or_else(|| output.page.clone());
        page.set_fragment(None);
        output.insert(address, Some(kind), "", Some(&page));
    }
    PageManifest {
        focus,
        ..output.finish(title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn generic_feed_responses_keep_other_xml_and_json_as_files() {
        let cases = [
            (
                "application/xml",
                r#"<catalog><item endpoint="/archive">File</item></catalog>"#,
                false,
            ),
            (
                "application/json",
                r#"{"metadata":{"version":"https://jsonfeed.org/version/1.1"},"items":[]}"#,
                false,
            ),
            (
                "application/json",
                r#"{"version":"https://jsonfeed.org/version/1.1","items":[{"attachments":[{"url":"/download"}]}]}"#,
                true,
            ),
        ];
        for (mime, body, is_feed) in cases {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let server = thread::spawn(move || {
                let (mut connection, _) = listener.accept().unwrap();
                connection
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let request = BufReader::new(&connection);
                for line in request.lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(
                    connection,
                    "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ).unwrap();
            });
            let scan = scan(
                &Link::new(format!("{origin}/response"), 0),
                &Config::default(),
            )
            .unwrap();
            match scan {
                Scan::Feed(manifest) if is_feed => {
                    assert_eq!(manifest.resources[0].url, format!("{origin}/download"));
                }
                Scan::Asset(inspection) if !is_feed => {
                    assert_eq!(inspection.representation, http_asset::Representation::File);
                    assert_eq!(inspection.name.as_deref(), Some("response"));
                }
                _ => panic!("unexpected response representation for {body}"),
            }
            server.join().unwrap();
        }
    }

    #[test]
    #[ignore = "local HTTP fixture for the component benchmark"]
    fn measure_native_discovery() {
        let url = std::env::var("JIUDOWN_BENCH_URL").expect("fixture URL");
        let Scan::Resources(page) =
            scan(&Link::new(url, 0), &Config::default()).expect("local fixture")
        else {
            panic!("fixture contained no resources");
        };
        println!("JIUDOWN_MANIFEST {}", serde_json::to_string(&page).unwrap());
    }

    #[test]
    fn discovers_typed_and_extensionless_resources_without_altering_queries() {
        let url = Url::parse("https://example.org/final/page").unwrap();
        let page = extract(
            &url,
            r#"
           <title>测试 页面</title><base href="/assets/">
           <a href="report.pdf?key=123&amp;sig=456#heading">报告</a>
           <a href="report.pdf?key=123&amp;sig=456#other">重复</a>
           <a href="/download?id=1" download="数据.csv">下载</a>
           <a href="file:///C:/secret.pdf">排除</a>
           <a href="magnet:?xt=urn:btmh:1220abcdef">种子</a>
           <meta property="og:image" content="cover.png">
           <img data-src="lazy.webp" srcset="low.jpg 1x, high.jpg 2x">
           <video><source src="/stream"></video>
           <script type="application/ld+json">{"@type":"AudioObject","contentUrl":"/song"}</script>
        "#,
        );
        assert_eq!(page.title, "测试 页面");
        assert_eq!(page.resources.len(), 8);
        assert!(
            page.resources
                .iter()
                .all(|resource| resource.referer == url.as_str())
        );
        assert!(page.resources.iter().any(
            |resource| resource.url == "https://example.org/assets/report.pdf?key=123&sig=456"
        ));
        assert!(
            page.resources
                .iter()
                .any(|resource| resource.url.ends_with("/stream") && resource.kind == "video")
        );
        assert!(
            page.resources
                .iter()
                .any(|resource| resource.url.ends_with("/song") && resource.kind == "audio")
        );
    }
}
