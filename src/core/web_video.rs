use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use url::Url;

use crate::{
    http_asset,
    matroska::{self, Metadata, Source},
    model::{Config, Level, Link, MediaBackend},
    runtime,
};

use super::{Event, Resolved, TaskPatch, empty_patch, segments::resource_url, transcode};

pub(super) fn probe(
    link: &Link,
    config: &Config,
    evidence: &mut http_asset::Inspection,
) -> Option<Resolved> {
    let Metadata {
        source,
        title,
        high_fps,
    } = if evidence.prefix_checked {
        evidence.matroska.take()?
    } else {
        let url = Url::parse(&link.url).ok()?;
        resource_url(&url, url.as_str()).ok()?;
        let http = http_asset::client(config, Duration::from_secs(8)).ok()?;
        let mut response = http_asset::prefix_request(&http, link).send().ok()?;
        matroska::inspect(&http_asset::read_prefix(&mut response).ok()?)?
    };
    let title = title.unwrap_or_else(|| http_asset::url_filename(&link.url));
    let height = source.height;
    Some(Resolved {
        title,
        levels: vec![Level {
            height,
            label: format!("{height}P{}", if high_fps { " 高帧率" } else { "" }),
            selector: String::new(),
        }],
        images: Vec::new(),
        media_backend: MediaBackend::DirectMatroska(source),
    })
}

pub(super) fn download(
    id: &str,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
    source: Source,
) -> Result<PathBuf, String> {
    let base = Path::new(&config.download_dir);
    if link.original_video() {
        return http_asset::download_matroska(id, link, config, events, base, source);
    }
    if link.audio() && source.audio.is_none() {
        return Err("此视频没有可导出的音轨".to_owned());
    }
    if !runtime::available(ffmpeg) {
        return Err("转换输出需要 FFmpeg，可通过顶部的「安装」补齐".to_owned());
    }
    let staging = base.join(".jiudown-media");
    let input = http_asset::download_matroska(id, link, config, events, &staging, source)?;
    let filename = input.file_name().expect("download name");
    let target = base.join(filename).with_extension(link.format());
    let temporary = tempfile::tempdir_in(&staging).map_err(|error| error.to_string())?;
    let converted = temporary
        .path()
        .join(filename)
        .with_extension(link.format());
    let _ = events.send(Event::Progress(
        id.to_owned(),
        TaskPatch {
            progress: Some(0.0),
            speed: Some("正在转换".to_owned()),
            ..empty_patch()
        },
    ));
    let result = transcode::convert_matroska(&input, &converted, ffmpeg, link, source)
        .and_then(|()| fs::rename(converted, &target).map_err(|error| error.to_string()));
    let _ = fs::remove_file(input);
    result.map(|()| target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{media, resolver},
        model::{ORIGINAL_MEDIA, PageResource},
    };
    use std::sync::mpsc;

    #[test]
    #[ignore = "run tools/verify_web_video.py against the local media fixture"]
    fn web_video_fixture() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = env("JIUDOWN_WEB_VIDEO_URL");
        let referer = env("JIUDOWN_WEB_VIDEO_REFERER");
        let config = Config {
            download_dir: env("JIUDOWN_WEB_VIDEO_OUT"),
            ..Config::default()
        };
        let ytdlp = PathBuf::from(env("JIUDOWN_WEB_VIDEO_YTDLP"));
        let ffmpeg = PathBuf::from(env("JIUDOWN_WEB_VIDEO_FFMPEG"));
        let engine = env("JIUDOWN_WEB_VIDEO_ENGINE");
        let mut link = Link::new(
            url.clone(),
            env("JIUDOWN_WEB_VIDEO_FORMAT").parse().unwrap(),
        );
        link.page_resource = Some(PageResource {
            category: None,
            url: url.clone(),
            name: "fixture".to_owned(),
            kind: "video".to_owned(),
            referer: referer.clone(),
            selected: true,
        });
        let (tx, _rx) = mpsc::channel();
        if engine == "ytdlp" {
            let result = media::probe(&ytdlp, &url, &config, Some(&referer)).unwrap();
            link.levels = result.levels;
            let output = media::download(&link.id, &ytdlp, &ffmpeg, &config, &link, &tx).unwrap();
            println!("JIUDOWN_OUTPUT {}", output.display());
            return;
        }
        let event = resolver::resolve(resolver::Request {
            link: link.clone(),
            config: config.clone(),
            ytdlp: ffmpeg
                .with_file_name("missing-native-tools")
                .join("yt-dlp.exe"),
        });
        let Event::Resolved(id, result) = event else {
            panic!("expected native video resolution")
        };
        assert_eq!(id, link.id);
        let result = result.unwrap();
        let MediaBackend::DirectMatroska(source) = result.media_backend else {
            panic!("expected Matroska-based resolver")
        };
        assert_eq!(result.title, "JiuDown Video");
        assert_eq!(result.levels[0].label, "180P 高帧率");
        assert_eq!(
            source.container.extension(),
            env("JIUDOWN_WEB_VIDEO_CONTAINER")
        );
        link.levels = result.levels;
        link.media_backend = result.media_backend;
        if engine == "silent" {
            assert!(source.audio.is_none());
            link.format_index = 3;
            assert!(
                download(&link.id, &ffmpeg, &config, &link, &tx, source)
                    .unwrap_err()
                    .contains("没有可导出的音轨")
            );
            link.format_index = ORIGINAL_MEDIA;
        }
        let tool = if link.original_video() {
            ffmpeg.with_extension("missing")
        } else {
            ffmpeg
        };
        let output = download(&link.id, &tool, &config, &link, &tx, source);
        if engine == "changed" {
            assert!(output.unwrap_err().contains("轨道已变化"));
            assert!(fs::read_dir(&config.download_dir).unwrap().next().is_none());
            return;
        }
        println!("JIUDOWN_OUTPUT {}", output.unwrap().display());
    }
}
