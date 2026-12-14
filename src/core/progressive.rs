use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use reqwest::{StatusCode, header::CONTENT_RANGE};
use serde_json::Value;
use url::Url;

use crate::{
    http_asset,
    model::{Config, Level, Link, MediaBackend},
    mp4_metadata::{self, Location, Metadata},
    process, runtime,
};

use super::{
    Event, Resolved,
    segments::{Part, RangeSource, open_part, resource_url},
    transcode,
};

const MAX_MOVIE_BYTES: u64 = 128 * 1024;

pub(super) fn probe(
    ffprobe: &Path,
    link: &Link,
    config: &Config,
    evidence: &http_asset::Inspection,
) -> Result<Resolved, String> {
    if let Some(metadata) = &evidence.mp4 {
        return Ok(resolved(link, metadata));
    }
    if !evidence.prefix_checked
        && let Some(metadata) = read_mp4(link, config)
    {
        return Ok(resolved(link, &metadata));
    }
    if !config.proxy.trim().is_empty() || !runtime::available(ffprobe) {
        return Err("无法确认此直链视频的画质".to_owned());
    }
    let metadata = probe_mp4(ffprobe, link)?;
    Ok(resolved(link, &metadata))
}

fn read_mp4(link: &Link, config: &Config) -> Option<Metadata> {
    let url = Url::parse(&link.url).ok()?;
    resource_url(&url, url.as_str()).ok()?;
    let client = http_asset::client(config, Duration::from_secs(5)).ok()?;
    let mut response = http_asset::prefix_request(&client, link).send().ok()?;
    let bytes = http_asset::read_prefix(&mut response).ok()?;
    match mp4_metadata::locate(&bytes)? {
        Location::Movie(movie) => mp4_metadata::parse(movie),
        Location::ReadAt { start, size }
            if response.status() == StatusCode::PARTIAL_CONTENT
                && http_asset::strong_etag(&response).is_some() =>
        {
            let length = response
                .headers()
                .get(CONTENT_RANGE)?
                .to_str()
                .ok()?
                .rsplit_once('/')?
                .1
                .parse::<u64>()
                .ok()?;
            let source = RangeSource::from_response(&response, Some(length)).ok()?;
            let available = length.checked_sub(start)?;
            let wanted = size.unwrap_or(available.min(MAX_MOVIE_BYTES));
            if !(8..=MAX_MOVIE_BYTES).contains(&wanted) || wanted > available {
                return None;
            }
            let part = Part {
                url: source.url.clone(),
                range: Some(start..=start + wanted - 1),
            };
            let reply = open_part(&client, link, &part, Some(&source), 0).ok()?;
            if http_asset::strong_etag(&reply.body) != http_asset::strong_etag(&response) {
                return None;
            }
            let mut movie = Vec::with_capacity(wanted as usize);
            reply.body.take(wanted + 1).read_to_end(&mut movie).ok()?;
            if movie.len() as u64 != wanted {
                return None;
            }
            mp4_metadata::read_at(&movie)
        }
        Location::ReadAt { .. } => None,
    }
}

fn probe_mp4(ffprobe: &Path, link: &Link) -> Result<Metadata, String> {
    let info = probe_metadata(
        ffprobe,
        link,
        "mov",
        Some("mov"),
        "stream=codec_type,height,avg_frame_rate:stream_disposition=attached_pic:format_tags=major_brand,title",
    )?;
    let tags = &info["format"]["tags"];
    if tags["major_brand"]
        .as_str()
        .is_none_or(|brand| brand.trim().is_empty() || brand.trim() == "qt")
    {
        return Err("此媒体未确认是 MP4 容器".to_owned());
    }
    let streams = info["streams"]
        .as_array()
        .ok_or_else(|| "MP4 没有视频轨".to_owned())?;
    let mut videos = streams.iter().filter(|stream| {
        stream["codec_type"] == "video" && stream["disposition"]["attached_pic"].as_u64() != Some(1)
    });
    let video = videos.next().ok_or_else(|| "MP4 没有视频轨".to_owned())?;
    if videos.next().is_some() {
        return Err("多视频轨需要兼容模式".to_owned());
    }
    let height = video["height"]
        .as_u64()
        .and_then(|height| u32::try_from(height).ok())
        .filter(|height| *height != 0)
        .ok_or_else(|| "MP4 没有可确认的画质".to_owned())?;
    let high_fps = video["avg_frame_rate"]
        .as_str()
        .and_then(|rate| {
            let (frames, seconds) = rate.split_once('/')?;
            let seconds = seconds.parse::<f64>().ok()?;
            (seconds > 0.0).then_some(frames.parse::<f64>().ok()? / seconds)
        })
        .is_some_and(|fps| fps >= 50.0);
    let title = tags["title"]
        .as_str()
        .filter(|title| !title.trim().is_empty())
        .map(|title| title.chars().take(200).collect::<String>());
    Ok(Metadata {
        height,
        high_fps,
        title,
    })
}

fn resolved(link: &Link, metadata: &Metadata) -> Resolved {
    let Metadata {
        height,
        high_fps,
        title,
    } = metadata;
    let title = title
        .clone()
        .unwrap_or_else(|| http_asset::url_filename(&link.url));
    let label = format!("{height}P{}", if *high_fps { " 高帧率" } else { "" });
    Resolved {
        title: if title.is_empty() {
            "MP4 视频".to_owned()
        } else {
            title
        },
        levels: vec![Level {
            label,
            selector: String::new(),
            height: *height,
        }],
        images: Vec::new(),
        media_backend: MediaBackend::DirectMp4,
    }
}

pub(super) fn probe_metadata(
    ffprobe: &Path,
    link: &Link,
    formats: &str,
    demuxer: Option<&str>,
    entries: &str,
) -> Result<Value, String> {
    let url = url::Url::parse(&link.url).map_err(|_| "媒体地址无效".to_owned())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("此媒体地址需要兼容解析".to_owned());
    }
    let mut command = process::command(&runtime::prepare(ffprobe)?);
    for variable in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
        command.env_remove(variable);
    }
    command.args([
        "-v",
        "error",
        "-rw_timeout",
        "8000000",
        "-protocol_whitelist",
        "http,https,tcp,tls",
        "-format_whitelist",
        formats,
        "-probesize",
        "2097152",
        "-analyzeduration",
        "1500000",
        "-show_entries",
        entries,
        "-of",
        "json",
    ]);
    if let Some(demuxer) = demuxer {
        command.args(["-f", demuxer]);
    }
    if let Some(referer) = link
        .page_resource
        .as_ref()
        .map(|resource| resource.referer.as_str())
        .filter(|referer| !referer.is_empty())
    {
        reqwest::header::HeaderValue::from_str(referer).map_err(|_| "媒体来源页无效".to_owned())?;
        command.args(["-referer", referer]);
    }
    command.args(["-i", url.as_str()]);
    let output = process::capture(command, None, Duration::from_secs(16), 64 * 1024)?;
    if !output.status.success() {
        return Err("无法读取直链媒体元数据".to_owned());
    }
    serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())
}

pub(super) fn download(
    id: &str,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let base = Path::new(&config.download_dir);
    if link.format() == "mp4" {
        return http_asset::download_mp4(id, link, config, tx, base);
    }
    if !runtime::available(ffmpeg) {
        return Err("转换输出需要 FFmpeg，可通过顶部的「安装」补齐".to_owned());
    }
    let staging = base.join(".jiudown-media");
    let input = http_asset::download_mp4(id, link, config, tx, &staging)?;
    let converted = transcode::convert_output(&input, ffmpeg, link, id, tx);
    let output = match converted {
        Ok(output) => output,
        Err(error) => {
            let _ = fs::remove_file(input.with_extension(link.format()));
            return Err(error);
        }
    };
    let target = base.join(output.file_name().expect("converted file name"));
    fs::rename(&output, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{media, resolver},
        model::PageResource,
    };

    #[test]
    #[ignore = "run tools/verify_mp4.py with bundled FFmpeg and a local video fixture"]
    fn mp4_fixture() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = env("JIUDOWN_MP4_URL");
        let mut link = Link::new(url.clone(), env("JIUDOWN_MP4_FORMAT").parse().unwrap());
        let referer = env("JIUDOWN_MP4_REFERER");
        link.page_resource = Some(PageResource {
            category: None,
            url: url.clone(),
            name: "fixture".to_owned(),
            kind: "video".to_owned(),
            referer: referer.clone(),
            selected: true,
        });
        let config = Config {
            download_dir: env("JIUDOWN_MP4_OUT"),
            ..Config::default()
        };
        let ffmpeg = PathBuf::from(env("JIUDOWN_MP4_FFMPEG"));
        let ytdlp = PathBuf::from(env("JIUDOWN_MP4_YTDLP"));
        let engine = env("JIUDOWN_MP4_ENGINE");
        let result = match engine.as_str() {
            "native" | "fallback" => {
                let missing = if engine == "native" {
                    ytdlp
                        .parent()
                        .unwrap()
                        .join("missing-fixture-tools")
                        .join("yt-dlp.exe")
                } else {
                    ytdlp.with_extension("absent")
                };
                let event = resolver::resolve(resolver::Request {
                    link: link.clone(),
                    config: config.clone(),
                    ytdlp: missing,
                });
                let Event::Resolved(id, result) = event else {
                    panic!("expected media resolution")
                };
                assert_eq!(id, link.id);
                result
            }
            "ffprobe" => probe_mp4(&ffmpeg.with_file_name("ffprobe.exe"), &link)
                .map(|metadata| resolved(&link, &metadata)),
            "ytdlp" => media::probe(&ytdlp, &url, &config, Some(&referer)),
            _ => panic!("unknown fixture engine"),
        };
        let resolved = result.unwrap();
        if let Ok(title) = std::env::var("JIUDOWN_MP4_TITLE") {
            assert_eq!(resolved.title, title);
        }
        if let Ok(label) = std::env::var("JIUDOWN_MP4_LABEL") {
            assert_eq!(resolved.levels[0].label, label);
        }
        link.levels = resolved.levels;
        link.media_backend = resolved.media_backend;
        if engine != "ytdlp" {
            assert_eq!(link.media_backend, MediaBackend::DirectMp4);
            assert_eq!(link.levels.len(), 1);
            assert_eq!(link.levels[0].height, 180);
        }
        let (tx, _) = std::sync::mpsc::channel();
        let output = if engine != "ytdlp" {
            let converter = if link.format() == "mp4" {
                ffmpeg.with_extension("absent")
            } else {
                ffmpeg
            };
            download(&link.id, &converter, &config, &link, &tx)
        } else {
            media::download(&link.id, &ytdlp, &ffmpeg, &config, &link, &tx)
        }
        .unwrap();
        println!("JIUDOWN_OUTPUT {}", output.display());
    }
}
