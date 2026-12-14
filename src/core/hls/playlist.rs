use std::{io::Read, time::Duration};

use m3u8_rs::{MediaPlaylist, Playlist};
use reqwest::blocking::Client;
use url::Url;

use crate::{
    core::{
        Resolved,
        segments::{Part, Track, resource_url},
    },
    http_asset,
    model::{Config, Level, Link},
};

const MAX_PLAYLIST_BYTES: u64 = 1024 * 1024;
const MAX_PART_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARTS: usize = 20_000;

pub(super) struct Loaded {
    pub playlist: Playlist,
    pub keys: Option<super::keys::Rules>,
}

pub(super) fn load(client: &Client, url: &Url, link: &Link) -> Result<(Url, Loaded), String> {
    let response = http_asset::with_referer(client.get(url.clone()), link)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| format!("无法读取 HLS 清单：{}", error.without_url()))?;
    let base = response.url().clone();
    let mut bytes = Vec::new();
    response
        .take(MAX_PLAYLIST_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_PLAYLIST_BYTES {
        return Err("HLS 清单超过 1 MiB".to_owned());
    }
    let data = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let text = std::str::from_utf8(data).map_err(|_| "HLS 清单编码无效".to_owned())?;
    // Preserve behavior for directives the v7 parser may not understand.
    if text.lines().any(|line| {
        let name = line.trim().split(':').next().unwrap_or_default();
        matches!(
            name,
            "#EXT-X-DEFINE"
                | "#EXT-X-SKIP"
                | "#EXT-X-PART"
                | "#EXT-X-GAP"
                | "#EXT-X-CONTENT-STEERING"
                | "#EXT-X-I-FRAMES-ONLY"
                | "#EXT-X-START"
        )
    }) {
        return Err("HLS 清单需要兼容模式处理扩展指令".to_owned());
    }
    // The parser treats key tags as per-segment and does not accept a bare
    // METHOD=NONE. Track their RFC scope on the original lines first.
    let captured = super::keys::read(&base, text)?;
    let data = captured
        .as_ref()
        .map_or(data, |(clean, _)| clean.as_bytes());
    match m3u8_rs::parse_playlist(data) {
        Ok((remaining, playlist)) if remaining.iter().all(u8::is_ascii_whitespace) => {
            let keys = captured.map(|(_, rules)| rules);
            if keys.is_some() && matches!(playlist, Playlist::MasterPlaylist(_)) {
                return Err("主清单含有媒体分片密钥，需要兼容模式".to_owned());
            }
            Ok((base, Loaded { playlist, keys }))
        }
        _ => Err("HLS 清单格式无效或包含未解析内容".to_owned()),
    }
}

fn part(
    base: &Url,
    address: &str,
    range: Option<&m3u8_rs::ByteRange>,
    previous: Option<&Part>,
) -> Result<Part, String> {
    let url = resource_url(base, address)?;
    let range = if let Some(range) = range {
        let begin = range
            .offset
            .or_else(|| {
                let previous = previous.filter(|previous| previous.url == url)?;
                previous.range.as_ref()?.end().checked_add(1)
            })
            .ok_or_else(|| "HLS 分片的隐式范围缺少同文件前段".to_owned())?;
        let end = range
            .length
            .checked_sub(1)
            .and_then(|length| begin.checked_add(length))
            .ok_or_else(|| "HLS 分片字节范围无效".to_owned())?;
        Some(begin..=end)
    } else {
        None
    };
    Ok(Part { url, range })
}

pub(super) fn segments(
    base: &Url,
    list: &MediaPlaylist,
    keys: Option<&super::keys::Rules>,
) -> Result<Track, String> {
    if !list.end_list || list.segments.is_empty() {
        return Err("直播或未结束的 HLS 清单需要兼容模式".to_owned());
    }
    if list.segments.len() > MAX_PARTS {
        return Err("HLS 分片计划超出限制".to_owned());
    }
    let mut result = Track {
        initialization: None,
        segments: Vec::with_capacity(list.segments.len()),
        source: None,
        protection: keys
            .map(|rules| rules.plan(list))
            .transpose()?
            .flatten()
            .map(Box::new),
    };
    let mut part_bytes = 0usize;
    for segment in &list.segments {
        if segment.key.is_some() || segment.discontinuity {
            return Err("此 HLS 流使用未确认的加密或不连续时间戳，需要兼容模式".to_owned());
        }
        if !segment.duration.is_finite() || segment.duration <= 0.0 {
            return Err("HLS 分片时长无效".to_owned());
        }
        if let Some(map) = &segment.map {
            let init = part(base, &map.uri, map.byte_range.as_ref(), None)?;
            if let Some(previous) = &result.initialization {
                if *previous != init {
                    return Err("HLS 流更换了初始化段，需要兼容模式".to_owned());
                }
            } else if !result.segments.is_empty() {
                return Err("HLS 流在中途声明初始化段，需要兼容模式".to_owned());
            } else {
                result.initialization = Some(init);
            }
        }
        let segment = part(
            base,
            &segment.uri,
            segment.byte_range.as_ref(),
            result.segments.last(),
        )?;
        part_bytes += segment.url.as_str().len() + std::mem::size_of::<Part>();
        if part_bytes > MAX_PART_BYTES {
            return Err("HLS 分片计划超出限制".to_owned());
        }
        result.segments.push(segment);
    }
    Ok(result)
}

pub(super) fn probe(link: &Link, config: &Config) -> Result<Resolved, String> {
    let url = Url::parse(&link.url).map_err(|_| "无效 HLS 地址".to_owned())?;
    let http = http_asset::client(config, Duration::from_secs(12))?;
    let (base, loaded) = load(&http, &url, link)?;
    let levels = match loaded.playlist {
        Playlist::MasterPlaylist(list) => super::master::levels(&base, list)?,
        Playlist::MediaPlaylist(list) => {
            segments(&base, &list, loaded.keys.as_ref())?;
            vec![Level {
                label: "原始码流".to_owned(),
                selector: base.to_string(),
                height: 0,
            }]
        }
    };
    if levels.is_empty() {
        return Err("HLS 清单没有可下载的常规变体".to_owned());
    }
    let title = http_asset::url_filename(&link.url);
    let title = if title.is_empty() {
        "HLS 视频".to_owned()
    } else {
        title
    };
    Ok(Resolved {
        title,
        levels,
        images: Vec::new(),
        media_backend: crate::model::MediaBackend::Hls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implicit_byte_ranges_require_the_previous_segment_to_use_the_same_url() {
        let base = Url::parse("https://example.invalid/index.m3u8").unwrap();
        let first = m3u8_rs::ByteRange {
            length: 188,
            offset: Some(188),
        };
        let implicit = m3u8_rs::ByteRange {
            length: 188,
            offset: None,
        };
        let first = part(&base, "segment.ts?sig=1", Some(&first), None).unwrap();
        let second = part(&base, "segment.ts?sig=1", Some(&implicit), Some(&first)).unwrap();
        assert_eq!(second.range, Some(376..=563));
        assert!(part(&base, "segment.ts?sig=2", Some(&implicit), Some(&first)).is_err());
    }
}
