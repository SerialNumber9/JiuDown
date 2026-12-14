use std::{collections::HashSet, time::Duration};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use roxmltree::Document;
use serde_json::{Value, json};

use crate::model::Config;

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
    fn speed_score(&self) -> u64 {
        if self.seeders == 0 {
            return 0;
        }
        let s = self.seeders as u64;
        let l = self.leechers as u64;
        let ratio_bonus = (s * 100) / (l + 1);
        s * 1000 + ratio_bonus.min(5000)
    }
}

pub fn catalog_code(input: &str) -> Option<String> {
    let token = input.trim().trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    let (prefix, number) = token.split_once('-')?;
    if (2..=6).contains(&prefix.len())
        && (2..=5).contains(&number.len())
        && prefix.bytes().all(|b| b.is_ascii_alphabetic())
        && number.bytes().all(|b| b.is_ascii_digit())
    {
        Some(format!("{}-{}", prefix.to_ascii_uppercase(), number))
    } else {
        None
    }
}

pub fn search(query: &str, config: &Config) -> Result<Value, String> {
    let code = catalog_code(query).unwrap_or_else(|| query.trim().to_ascii_uppercase());
    if code.is_empty() {
        return Err("invalid_query: catalog code or keyword is required".to_owned());
    }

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
                Err(_) => errors.push("magnet search worker panicked".to_owned()),
            }
        }
    });

    all.sort_by(|a, b| {
        b.speed_score()
            .cmp(&a.speed_score())
            .then_with(|| b.seeders.cmp(&a.seeders))
    });
    let mut seen = HashSet::new();
    all.retain(|item| seen.insert(item.hash.clone()));

    if all.is_empty() {
        let detail = if errors.is_empty() {
            format!("no magnet links found for {code}")
        } else {
            format!("magnet search failed for {code}: {}", errors.join("; "))
        };
        return Err(detail);
    }

    let resources: Vec<Value> = all
        .iter()
        .take(50)
        .enumerate()
        .map(|(idx, item)| {
            json!({
                "url": item.magnet,
                "name": item.title,
                "kind": "magnet",
                "size": item.size,
                "seeders": item.seeders,
                "leechers": item.leechers,
                "speed_score": item.speed_score(),
                "recommended": idx == 0 && item.seeders > 0,
                "selected": idx == 0,
            })
        })
        .collect();

    Ok(json!({
        "code": code,
        "best": resources.first().cloned().unwrap_or(Value::Null),
        "count": resources.len(),
        "resources": resources,
    }))
}

fn fetch_rss(client: &reqwest::blocking::Client, endpoint: &str) -> Result<String, String> {
    let response = client
        .get(endpoint)
        .header("Accept", "application/rss+xml, application/xml, text/xml, */*")
        .send()
        .map_err(|err| format!("request failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response.text().map_err(|err| format!("read failed: {err}"))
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
                    "magnet-task".to_owned()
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
    fn recognizes_catalog_code_and_ranks_fastest_source() {
        assert_eq!(catalog_code("abc-123"), Some("ABC-123".to_owned()));
        assert_eq!(catalog_code("not-a-code"), None);
        let fast = MagnetCandidate {
            hash: "a".repeat(40),
            title: "fast".into(),
            size: "4 GiB".into(),
            seeders: 20,
            leechers: 2,
            magnet: String::new(),
        };
        let slow = MagnetCandidate {
            hash: "b".repeat(40),
            title: "slow".into(),
            size: "4 GiB".into(),
            seeders: 20,
            leechers: 300,
            magnet: String::new(),
        };
        assert!(fast.speed_score() > slow.speed_score());
    }
}
