use std::{collections::HashSet, io::Read, ops::RangeInclusive};

use reqwest::blocking::{Client, Response};
use roxmltree::{Document, Node, ParsingOptions};
use url::Url;

use crate::{
    core::segments::{Failure, Part, Track, resource_url},
    http_asset,
    model::{Level, Link},
};

use super::{
    indexed::Indexed,
    template::{AddressTemplate, MAX_PARTS, MAX_PLAN_BYTES, spend, spend_part},
};

const MAX_MANIFEST: u64 = 1024 * 1024;
const NAMESPACE: &str = "urn:mpeg:dash:schema:mpd:2011";
const XLINK: &str = "http://www.w3.org/1999/xlink";

pub(super) struct Manifest {
    pub title: String,
    pub video: Vec<Representation>,
    pub audio: Option<Representation>,
}

pub(super) struct Representation {
    pub id: String,
    height: u32,
    high_fps: bool,
    bandwidth: u64,
    base: Url,
    addressing: Addressing,
}

enum Addressing {
    Template(AddressTemplate),
    List(Track),
    Indexed(Indexed),
}

impl Representation {
    pub fn level(&self) -> Level {
        Level {
            selector: self.id.clone(),
            label: if self.height == 0 {
                "原始音轨".to_owned()
            } else {
                format!(
                    "{}P{}",
                    self.height,
                    if self.high_fps { " 高帧率" } else { "" }
                )
            },
            height: self.height,
        }
    }

    pub fn into_track(self, client: &Client, link: &Link) -> Result<Track, Failure> {
        match self.addressing {
            Addressing::Template(template) => template
                .track(&self.base, &self.id, self.bandwidth)
                .map_err(Failure::Unsupported),
            Addressing::List(track) => Ok(track),
            Addressing::Indexed(indexed) => indexed.track(client, link, self.base),
        }
    }
}

pub(super) fn load(client: &Client, link: &Link) -> Result<Manifest, String> {
    let url = Url::parse(&link.url).map_err(|_| "无效 DASH 地址")?;
    let url = resource_url(&url, url.as_str())?;
    let response = http_asset::with_referer(client.get(url), link)
        .send()
        .and_then(Response::error_for_status)
        .map_err(|error| format!("无法读取 DASH 清单：{}", error.without_url()))?;
    let base = response.url().clone();
    let mut bytes = Vec::new();
    response
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err("DASH 清单超过 1 MiB".to_owned());
    }
    let data = std::str::from_utf8(&bytes).map_err(|_| "DASH 清单编码无效")?;
    parse(&base, data.trim_start_matches('\u{feff}'))
}

fn parse(base: &Url, xml: &str) -> Result<Manifest, String> {
    let parsed = Document::parse_with_options(
        xml,
        ParsingOptions {
            nodes_limit: 60_000,
            ..Default::default()
        },
    )
    .map_err(|_| "DASH 清单 XML 无效或过大")?;
    let mpd = parsed.root_element();
    if !is(mpd, "MPD") || mpd.attribute("type").unwrap_or("static") != "static" {
        return Err("动态或直播 DASH 需要兼容模式".to_owned());
    }
    if mpd
        .descendants()
        .any(|node| is(node, "ContentProtection") || node.attribute((XLINK, "href")).is_some())
    {
        return Err("加密或引用外部定义的 DASH 需要兼容模式".to_owned());
    }
    let mut periods = children(mpd, "Period");
    let period = periods.next().ok_or("DASH 清单缺少媒体时段")?;
    if periods.next().is_some()
        || period
            .attribute("start")
            .map(duration_ns)
            .transpose()?
            .unwrap_or(0)
            != 0
    {
        return Err("多时段或非零起点的 DASH 需要兼容模式".to_owned());
    }
    let length = period
        .attribute("duration")
        .or_else(|| mpd.attribute("mediaPresentationDuration"))
        .map(duration_ns)
        .transpose()?;
    let period_base = base_at(&base_at(base, mpd)?, period)?;
    let mut titles = children(mpd, "ProgramInformation")
        .filter_map(|node| child(node, "Title"))
        .filter_map(|node| node.text());
    let title = titles
        .next()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(200).collect())
        .unwrap_or_else(|| http_asset::url_filename(base.as_str()));
    let mut video = Vec::new();
    let mut audio = None;
    let mut ids = HashSet::new();
    let mut budget = MAX_PLAN_BYTES;
    for set in children(period, "AdaptationSet") {
        let set_base = base_at(&period_base, set)?;
        let mut audio_tracks = Vec::new();
        let mut video_tracks = Vec::new();
        for node in children(set, "Representation") {
            if ids.len() >= 64 {
                return Err("DASH 档位数量超出限制".to_owned());
            }
            let mime = node
                .attribute("mimeType")
                .or_else(|| set.attribute("mimeType"));
            let kind = set
                .attribute("contentType")
                .or_else(|| mime.and_then(|value| value.split('/').next()));
            match (kind, mime) {
                (Some("text" | "image"), _) => continue,
                (Some("video"), Some("video/mp4")) | (Some("audio"), Some("audio/mp4")) => {}
                _ => return Err("此 DASH 流含未支持的轨道类型".to_owned()),
            }
            let id = node
                .attribute("id")
                .filter(|id| !id.is_empty() && id.len() <= 128)
                .ok_or("DASH 缺少有效的档位编号")?;
            if !ids.insert(id) {
                return Err("DASH 档位编号不唯一".to_owned());
            }
            let rep = representation(
                [period, set, node],
                &set_base,
                id,
                length,
                kind == Some("video"),
                &mut budget,
            )?;
            if rep.height > 0 {
                video_tracks.push(rep);
            } else {
                audio_tracks.push(rep);
            }
        }
        if !audio_tracks.is_empty() && (audio.is_some() || !video_tracks.is_empty()) {
            return Err("多音轨组的 DASH 需要兼容模式".to_owned());
        }
        video.extend(video_tracks);
        if !audio_tracks.is_empty() {
            audio = audio_tracks.into_iter().max_by_key(|rep| rep.bandwidth);
        }
    }
    if video.is_empty() && audio.is_none() {
        return Err("DASH 清单没有可下载轨道".to_owned());
    }
    video.sort_by_key(|rep| std::cmp::Reverse((rep.height, rep.high_fps, rep.bandwidth)));
    video.dedup_by_key(|rep| (rep.height, rep.high_fps));
    Ok(Manifest {
        title: if title.is_empty() {
            "DASH 点播".to_owned()
        } else {
            title
        },
        video,
        audio,
    })
}

fn representation(
    scope: [Node<'_, '_>; 3],
    base: &Url,
    id: &str,
    length: Option<u64>,
    is_video: bool,
    budget: &mut usize,
) -> Result<Representation, String> {
    let [_, set, node] = scope;
    let base = base_at(base, node)?;
    let attr = |name| node.attribute(name).or_else(|| set.attribute(name));
    let height = if is_video {
        attr("height")
            .and_then(|height| height.parse::<u32>().ok())
            .filter(|height| *height > 0)
            .ok_or("DASH 视频档位缺少画质")?
    } else {
        0
    };
    let bandwidth = node
        .attribute("bandwidth")
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .ok_or("DASH 档位缺少带宽")?;
    let high_fps = attr("frameRate")
        .and_then(|value| {
            let (numerator, denominator) = value.split_once('/').unwrap_or((value, "1"));
            let denominator = denominator.parse::<f64>().ok()?;
            (denominator > 0.0).then_some(numerator.parse::<f64>().ok()? / denominator)
        })
        .is_some_and(|fps| fps.is_finite() && fps >= 50.0);
    let templates: Vec<_> = scope
        .iter()
        .filter_map(|node| child(*node, "SegmentTemplate"))
        .collect();
    let lists: Vec<_> = scope
        .iter()
        .filter_map(|node| child(*node, "SegmentList"))
        .collect();
    let bases: Vec<_> = scope
        .iter()
        .filter_map(|node| child(*node, "SegmentBase"))
        .collect();
    let modes = [&templates, &lists, &bases]
        .into_iter()
        .filter(|entries| !entries.is_empty())
        .count();
    if modes != 1 {
        return Err("DASH 分片地址缺失或混合使用多种寻址方式".to_owned());
    }
    let addressing = if !templates.is_empty() {
        let template = AddressTemplate::parse(&templates, length)?;
        template.validate(&base, id, bandwidth)?;
        spend(budget, template.estimated_bytes())?;
        Addressing::Template(template)
    } else if !lists.is_empty() {
        Addressing::List(segment_list(&base, &lists, budget)?)
    } else {
        if child(node, "BaseURL").is_none() {
            return Err("DASH 索引轨道缺少独立文件地址".to_owned());
        }
        Addressing::Indexed(Indexed::new(&base, &bases, length)?)
    };
    spend(budget, base.as_str().len() + id.len())?;
    Ok(Representation {
        id: id.to_owned(),
        height,
        high_fps,
        bandwidth,
        base,
        addressing,
    })
}

fn segment_list(base: &Url, lists: &[Node<'_, '_>], budget: &mut usize) -> Result<Track, String> {
    if lists.iter().any(|node| {
        node.attribute("presentationTimeOffset")
            .is_some_and(|offset| offset != "0")
    }) {
        return Err("DASH 使用需要兼容处理的时间偏移".to_owned());
    }
    let init = lists
        .iter()
        .rev()
        .find_map(|node| child(*node, "Initialization"))
        .ok_or("DASH 分片列表缺少初始化段")?;
    let list = lists
        .iter()
        .rev()
        .find(|node| child(**node, "SegmentURL").is_some())
        .ok_or("DASH 分片列表为空")?;
    let mut part = |url: Option<&str>, range: Option<&str>| {
        if url.is_none() && range.is_none() {
            return Err("DASH 分片缺少有效的地址".to_owned());
        }
        let part = Part {
            url: resource_url(base, url.unwrap_or(""))?,
            range: range.map(byte_range).transpose()?,
        };
        spend_part(budget, &part)?;
        Ok(part)
    };
    let initialization = part(init.attribute("sourceURL"), init.attribute("range"))?;
    let segments = children(*list, "SegmentURL")
        .take(MAX_PARTS + 1)
        .map(|node| part(node.attribute("media"), node.attribute("mediaRange")))
        .collect::<Result<Vec<_>, _>>()?;
    if segments.len() > MAX_PARTS {
        return Err("DASH 分片数量超出限制".to_owned());
    }
    Ok(Track {
        initialization: Some(initialization),
        segments,
        source: None,
        protection: None,
    })
}

pub(super) fn byte_range(value: &str) -> Result<RangeInclusive<u64>, String> {
    (|| {
        let (start, end) = value.split_once('-')?;
        let start = start.parse::<u64>().ok()?;
        let end = end.parse::<u64>().ok()?;
        end.checked_sub(start)?.checked_add(1)?;
        Some(start..=end)
    })()
    .ok_or_else(|| "DASH 分片的字节范围无效".to_owned())
}

fn base_at(base: &Url, scope: Node<'_, '_>) -> Result<Url, String> {
    let mut nodes = children(scope, "BaseURL");
    let Some(node) = nodes.next() else {
        return Ok(base.clone());
    };
    if nodes.next().is_some() {
        return Err("多备用地址的 DASH 需要兼容模式".to_owned());
    }
    resource_url(base, node.text().unwrap_or_default().trim())
}

pub(super) fn is(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace().unwrap_or(NAMESPACE) == NAMESPACE
}

pub(super) fn children<'a, 'input: 'a, 'key>(
    node: Node<'a, 'input>,
    name: &'key str,
) -> impl Iterator<Item = Node<'a, 'input>> + use<'a, 'input, 'key> {
    node.children().filter(move |node| is(*node, name))
}

pub(super) fn child<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    name: &str,
) -> Option<Node<'a, 'input>> {
    children(node, name).next()
}

fn duration_ns(value: &str) -> Result<u64, String> {
    (|| {
        let mut rest = value.strip_prefix("PT")?;
        if rest.is_empty() {
            return None;
        }
        let mut ns = 0u64;
        for (name, seconds) in [('H', 3600), ('M', 60), ('S', 1)] {
            let Some((number, tail)) = rest.split_once(name) else {
                continue;
            };
            let (integer, fraction) = number.split_once('.').unwrap_or((number, ""));
            if fraction.len() > 9 || (name != 'S' && !fraction.is_empty()) {
                return None;
            }
            let whole = integer
                .parse::<u64>()
                .ok()?
                .checked_mul(seconds)?
                .checked_mul(1_000_000_000)?;
            ns = ns.checked_add(whole)?;
            if !fraction.is_empty() {
                ns = ns.checked_add(
                    fraction.parse::<u64>().ok()? * 10u64.pow(9 - fraction.len() as u32),
                )?;
            }
            rest = tail;
        }
        rest.is_empty().then_some(ns)
    })()
    .ok_or_else(|| "DASH 点播时长无效或需要兼容处理".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOD: &str = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT7.5S">
      <BaseURL>cdn/</BaseURL><Period>
        <SegmentTemplate initialization="init-$RepresentationID$.mp4" media="seg-$Number%03d$-$Time$.m4s?a=1&amp;b=2" timescale="2" startNumber="7">
          <SegmentTimeline><S d="4" r="-1"/></SegmentTimeline>
        </SegmentTemplate>
        <AdaptationSet mimeType="video/mp4"><Representation id="v" height="360" bandwidth="123"/></AdaptationSet>
      </Period></MPD>"#;

    #[test]
    fn expands_inherited_repetitions_with_fractional_period_and_signed_queries() {
        let base = Url::parse("https://cdn.example/watch/master.mpd").unwrap();
        let mut result = parse(&base, VOD).unwrap();
        let link = Link::new(base.to_string(), 0);
        let track = result
            .video
            .remove(0)
            .into_track(&Client::new(), &link)
            .unwrap();
        assert_eq!(
            track.initialization.unwrap().url.as_str(),
            "https://cdn.example/watch/cdn/init-v.mp4"
        );
        assert_eq!(track.segments.len(), 4);
        assert_eq!(
            track.segments[0].url.as_str(),
            "https://cdn.example/watch/cdn/seg-007-0.m4s?a=1&b=2"
        );
        assert_eq!(
            track.segments[3].url.as_str(),
            "https://cdn.example/watch/cdn/seg-010-12.m4s?a=1&b=2"
        );
    }

    #[test]
    fn unsupported_manifests_leave_native_resolution() {
        let base = Url::parse("https://cdn.example/master.mpd").unwrap();
        for xml in [
            VOD.replace("static", "dynamic"),
            VOD.replace("</Period>", "</Period><Period/>"),
            VOD.replace("<AdaptationSet", "<ContentProtection/><AdaptationSet"),
            VOD.replace("r=\"-1\"", "r=\"2147483647\""),
            VOD.replace("r=\"-1\"/>", "r=\"-1\"/><S d=\"4\"/>"),
            VOD.replace("init-$RepresentationID$.mp4", "file:///video.mp4"),
            format!("<!DOCTYPE MPD [<!ENTITY data SYSTEM 'file:///video.mp4'>]>{VOD}"),
        ] {
            assert!(parse(&base, &xml).is_err(), "{xml}");
        }
    }
}
