use std::{collections::HashSet, time::Duration};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use roxmltree::Document;
use url::Url;

use crate::{
    model::{Config, PageManifest, PageResource},
    page_resources::{Category, Focus},
};

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const PUBLIC_TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://exodus.desync.com:6969/announce",
    "udp://tracker.moeking.me:6969/announce",
    "udp://explodie.org:6969/announce",
    "http://nyaa.tracker.wf:7777/announce",
    "https://tracker.tamersunion.org:443/announce",
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct MagnetCandidate {
    hash: String,
    title: String,
    size: String,
    seeders: u32,
    leechers: u32,
    magnet: String,
}

impl MagnetCandidate {
    /// Composite speed score: prefers active seeders and high seeder-to-leecher ratio.
    fn speed_score(&self) -> u64 {
        if self.seeders == 0 {
            return 0;
        }
        let s = self.seeders as u64;
        let l = self.leechers as u64;
        // Base weight from seeder count + bonus for uncongested swarm ratio.
        let ratio_bonus = (s * 100) / (l + 1);
        s * 1000 + ratio_bonus.min(5000)
    }
}

pub(crate) fn discover(url: &str, config: &Config) -> Result<PageManifest, String> {
    let parsed = Url::parse(url).map_err(|_| "无效的番号检索地址".to_owned())?;
    let code = parsed
        .host_str()
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase)
        .ok_or_else(|| "未能识别番号".to_owned())?;

    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(DESKTOP_UA);
    if !config.proxy.is_empty() {
        let proxy = reqwest::Proxy::all(&config.proxy).map_err(|err| err.to_string())?;
        builder = builder.proxy(proxy);
    }
    let client = builder.build().map_err(|err| err.to_string())?;

    let encoded_query = utf8_percent_encode(&code, NON_ALPHANUMERIC).to_string();
    let endpoints = [
        format!("https://sukebei.nyaa.si/?page=rss&q={encoded_query}&c=0_0&f=0&s=seeders&o=desc"),
        format!("https://nyaa.si/?page=rss&q={encoded_query}&c=0_0&f=0&s=seeders&o=desc"),
    ];

    let mut all = Vec::new();
    let mut errors = Vec::new();
    std::thread::scope(|scope| {
        let handles: Vec<_> = endpoints
            .iter()
            .map(|endpoint| scope.spawn(|| fetch_rss(&client, endpoint)))
            .collect();
        for handle in handles {
            match handle.join() {
                Ok(Ok(xml)) => all.extend(parse_nyaa_rss(&xml)),
                Ok(Err(err)) => errors.push(err),
                Err(_) => errors.push("磁力检索线程异常".to_owned()),
            }
        }
    });

    // Deduplicate by lowercase info-hash, keeping the fastest-ranked source at the top.
    all.sort_by(|a, b| {
        b.speed_score()
            .cmp(&a.speed_score())
            .then_with(|| b.seeders.cmp(&a.seeders))
    });
    let mut seen = HashSet::new();
    all.retain(|item| seen.insert(item.hash.clone()));

    if all.is_empty() {
        let detail = if errors.is_empty() {
            format!("未检索到 {code} 的可用磁力链")
        } else {
            format!(
                "未能检索到 {code} 的磁力链，请检查网络或代理设置。\n{}",
                errors.join("\n")
            )
        };
        return Err(detail);
    }

    let resources: Vec<PageResource> = all
        .into_iter()
        .take(50)
        .enumerate()
        .map(|(idx, item)| {
            let best_tag = if idx == 0 && item.seeders > 0 {
                "⚡ 最速推荐 · "
            } else {
                ""
            };
            let meta = match (item.size.is_empty(), item.seeders, item.leechers) {
                (false, s, l) if s > 0 => format!("[{} · {}做种/{}下载] ", item.size, s, l),
                (false, _, _) => format!("[{}] ", item.size),
                (true, s, l) if s > 0 => format!("[{}做种/{}下载] ", s, l),
                _ => String::new(),
            };
            PageResource {
                category: Some(Category::Torrent),
                url: item.magnet,
                name: format!("{best_tag}{meta}{}", item.title),
                kind: "magnet".to_owned(),
                referer: String::new(),
                selected: idx == 0,
            }
        })
        .collect();

    let primary_count = resources.len();
    Ok(PageManifest {
        focus: Focus::Auto,
        primary_count,
        title: format!("{code} · 磁力检索"),
        folder: None,
        resources,
        truncated: false,
    })
}

fn fetch_rss(client: &reqwest::blocking::Client, endpoint: &str) -> Result<String, String> {
    let response = client
        .get(endpoint)
        .header("Accept", "application/rss+xml, application/xml, text/xml, */*")
        .send()
        .map_err(|err| format!("请求磁力索引失败：{err}"))?;
    if !response.status().is_success() {
        return Err(format!("磁力索引返回 HTTP {}", response.status().as_u16()));
    }
    response
        .text()
        .map_err(|err| format!("读取磁力索引响应失败：{err}"))
}

fn parse_nyaa_rss(xml: &str) -> Vec<MagnetCandidate> {
    let Ok(doc) = Document::parse(xml) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("item")) {
        let mut title = String::new();
        let mut hash = String::new();
        let mut size = String::new();
        let mut seeders = 0u32;
        let mut leechers = 0u32;

        for child in node.children().filter(|c| c.is_element()) {
            let name = child.tag_name().name();
            let text = child.text().unwrap_or("").trim();
            match name {
                "title" => title = text.to_owned(),
                "infoHash" => hash = text.to_ascii_lowercase(),
                "size" => size = text.to_owned(),
                "seeders" => seeders = text.parse::<u32>().unwrap_or(0),
                "leechers" => leechers = text.parse::<u32>().unwrap_or(0),
                _ => {}
            }
        }

        if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            let magnet = build_magnet(&hash, &title);
            results.push(MagnetCandidate {
                hash,
                title: if title.is_empty() {
                    "磁力任务".to_owned()
                } else {
                    title
                },
                size,
                seeders,
                leechers,
                magnet,
            });
        }
    }
    results
}

fn build_magnet(hash: &str, title: &str) -> String {
    let mut uri = format!("magnet:?xt=urn:btih:{hash}");
    if !title.is_empty() {
        let dn = utf8_percent_encode(title, NON_ALPHANUMERIC);
        uri.push_str(&format!("&dn={dn}"));
    }
    for tracker in PUBLIC_TRACKERS {
        let tr = utf8_percent_encode(tracker, NON_ALPHANUMERIC);
        uri.push_str(&format!("&tr={tr}"));
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss_items_and_builds_magnet_links() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:nyaa="https://nyaa.si/xmlns/nyaa">
          <channel>
            <item>
              <title>SAMPLE-101 1080p</title>
              <nyaa:infoHash>0123456789abcdef0123456789abcdef01234567</nyaa:infoHash>
              <nyaa:size>4.2 GiB</nyaa:size>
              <nyaa:seeders>18</nyaa:seeders>
              <nyaa:leechers>2</nyaa:leechers>
            </item>
          </channel>
        </rss>"#;

        let items = parse_nyaa_rss(xml);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "SAMPLE-101 1080p");
        assert_eq!(items[0].size, "4.2 GiB");
        assert_eq!(items[0].seeders, 18);
        assert_eq!(items[0].leechers, 2);
        assert!(
            items[0]
                .magnet
                .starts_with("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=")
        );
    }

    #[test]
    fn speed_score_prefers_healthy_low_congestion_swarms() {
        let fast = MagnetCandidate {
            hash: "a".repeat(40),
            title: "fast".into(),
            size: "4 GiB".into(),
            seeders: 20,
            leechers: 2,
            magnet: String::new(),
        };
        let congested = MagnetCandidate {
            hash: "b".repeat(40),
            title: "congested".into(),
            size: "4 GiB".into(),
            seeders: 20,
            leechers: 400,
            magnet: String::new(),
        };
        let dead = MagnetCandidate {
            hash: "c".repeat(40),
            title: "dead".into(),
            size: "4 GiB".into(),
            seeders: 0,
            leechers: 50,
            magnet: String::new(),
        };
        assert!(fast.speed_score() > congested.speed_score());
        assert!(congested.speed_score() > dead.speed_score());
        assert_eq!(dead.speed_score(), 0);
    }
}
