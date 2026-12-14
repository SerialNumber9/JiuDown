use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use url::Url;

use crate::{
    audio_format::{self, AudioKind, AudioSource},
    http_asset,
    model::{Config, Level, Link, MediaBackend},
    runtime,
};

use super::{Event, Resolved, progressive::probe_metadata, segments::resource_url, transcode};

pub(super) fn probe(
    ffprobe: &Path,
    link: &Link,
    config: &Config,
    evidence: &http_asset::Inspection,
) -> Result<Resolved, String> {
    let source = if evidence.prefix_checked {
        evidence.audio
    } else {
        probe_prefix(link, config).ok().flatten()
    };
    let (source, title) = if let Some(source) = source {
        (source, None)
    } else if config.proxy.trim().is_empty() && runtime::available(ffprobe) {
        probe_audio_metadata(ffprobe, link)?
    } else {
        return Err("无法确认此音频的原始格式".to_owned());
    };
    let title = title
        .or_else(|| {
            link.page_resource
                .as_ref()
                .map(|resource| resource.name.clone())
                .filter(|name| !name.trim().is_empty())
        })
        .unwrap_or_else(|| http_asset::url_filename(&link.url));
    let channels = match source.channels {
        1 => "单声道".to_owned(),
        2 => "双声道".to_owned(),
        channels => format!("{channels} 声道"),
    };
    Ok(Resolved {
        title: if title.is_empty() {
            "音频文件".to_owned()
        } else {
            title
        },
        levels: vec![Level {
            label: format!("原始音轨 · {channels}"),
            selector: String::new(),
            height: 0,
        }],
        images: Vec::new(),
        media_backend: MediaBackend::DirectAudio(source),
    })
}

fn probe_prefix(link: &Link, config: &Config) -> Result<Option<AudioSource>, String> {
    let url = Url::parse(&link.url).map_err(|_| "音频地址无效")?;
    resource_url(&url, url.as_str())?;
    let client = http_asset::client(config, Duration::from_secs(10))?;
    let mut response = http_asset::prefix_request(&client, link)
        .send()
        .map_err(|error| error.without_url().to_string())?;
    Ok(audio_format::inspect(&http_asset::read_prefix(
        &mut response,
    )?))
}

fn probe_audio_metadata(
    ffprobe: &Path,
    link: &Link,
) -> Result<(AudioSource, Option<String>), String> {
    let info = probe_metadata(
        ffprobe,
        link,
        "mp3,wav,flac,mov,aac,ogg,aiff,ac3,eac3",
        None,
        "stream=codec_type,codec_name,channels:stream_disposition=attached_pic:format=format_name:format_tags=major_brand,title",
    )?;
    let streams = info["streams"]
        .as_array()
        .ok_or("音频文件未包含可确认的轨道")?;
    let mut audio = streams
        .iter()
        .filter(|stream| stream["codec_type"] == "audio");
    let stream = audio.next().ok_or("音频文件未包含可确认的轨道")?;
    if audio.next().is_some()
        || streams.iter().any(|stream| {
            stream["codec_type"] == "video"
                && stream["disposition"]["attached_pic"].as_u64() != Some(1)
        })
    {
        return Err("多音轨或含视频的文件需要兼容解析".to_owned());
    }
    let format = info["format"]["format_name"].as_str().unwrap_or_default();
    let codec = stream["codec_name"].as_str().unwrap_or_default();
    let kind = AudioKind::from_probe(format, codec).ok_or("未识别的音频容器")?;
    let tags = &info["format"]["tags"];
    if kind == AudioKind::M4a
        && tags["major_brand"]
            .as_str()
            .is_none_or(|brand| brand.trim().is_empty() || brand.trim() == "qt")
    {
        return Err("此音频未确认是 MPEG-4 容器".to_owned());
    }
    let channels = stream["channels"]
        .as_u64()
        .and_then(|count| u16::try_from(count).ok())
        .filter(|count| *count > 0)
        .ok_or("音频没有可确认的声道")?;
    let title = tags["title"]
        .as_str()
        .filter(|title| !title.trim().is_empty())
        .map(|title| title.chars().take(200).collect());
    Ok((
        AudioSource {
            kind,
            channels,
            exact_conversion: false,
        },
        title,
    ))
}

pub(super) fn download(
    id: &str,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
    source: AudioSource,
) -> Result<PathBuf, String> {
    let base = Path::new(&config.download_dir);
    let wanted_channels = if link.channel_index == 0 { 1 } else { 2 };
    let identical = link.audio()
        && source.exact_conversion
        && source.kind.extension() == link.format()
        && source.channels == wanted_channels;
    if link.original_audio() || identical {
        return http_asset::download_audio(id, link, config, tx, base, source, identical);
    }
    if !runtime::available(ffmpeg) {
        return Err("转换音频需要 FFmpeg，可通过顶部的「安装」补齐".to_owned());
    }
    let staging = base.join(".jiudown-media");
    let input = http_asset::download_audio(id, link, config, tx, &staging, source, false)?;
    let name = input.file_name().expect("downloaded audio file");
    let target = base.join(name).with_extension(link.format());
    let temporary = staging.join(format!(".{id}-converted.{}", link.format()));
    let result = transcode::convert_audio(
        &input,
        &temporary,
        ffmpeg,
        link,
        source.kind.demuxer(),
        None,
    )
    .and_then(|()| fs::rename(&temporary, &target).map_err(|error| error.to_string()));
    if result.is_ok() {
        let _ = fs::remove_file(input);
    } else {
        let _ = fs::remove_file(temporary);
    }
    result.map(|()| target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{media, resolver},
        model::PageResource,
    };

    #[test]
    #[ignore = "run tools/verify_audio.py against locally generated audio"]
    fn audio_fixture() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = env("JIUDOWN_AUDIO_URL");
        let referer = env("JIUDOWN_AUDIO_REFERER");
        let mut link = Link::new(url.clone(), env("JIUDOWN_AUDIO_FORMAT").parse().unwrap());
        link.page_resource = Some(PageResource {
            category: None,
            url: url.clone(),
            name: "fixture".to_owned(),
            kind: "audio".to_owned(),
            referer: referer.clone(),
            selected: true,
        });
        link.channel_index = env("JIUDOWN_AUDIO_CHANNEL").parse().unwrap();
        let config = Config {
            download_dir: env("JIUDOWN_AUDIO_OUT"),
            ..Config::default()
        };
        let ffmpeg = PathBuf::from(env("JIUDOWN_AUDIO_FFMPEG"));
        let ytdlp = PathBuf::from(env("JIUDOWN_AUDIO_YTDLP"));
        let native = std::env::var_os("JIUDOWN_AUDIO_COMPAT").is_none();
        let (tx, _rx) = std::sync::mpsc::channel();
        let result = if native {
            let event = resolver::resolve(resolver::Request {
                link: link.clone(),
                config: config.clone(),
                ytdlp: ytdlp.clone(),
            });
            let Event::Resolved(id, result) = event else {
                panic!("expected audio resolution")
            };
            assert_eq!(id, link.id);
            let resolved = result.unwrap();
            let MediaBackend::DirectAudio(source) = resolved.media_backend else {
                panic!("expected native audio")
            };
            assert_eq!(source.kind.extension(), env("JIUDOWN_AUDIO_KIND"));
            let expected_channels = std::env::var("JIUDOWN_AUDIO_SOURCE_CHANNELS")
                .map_or(2, |channels| channels.parse().unwrap());
            assert_eq!(source.channels, expected_channels);
            link.levels = resolved.levels;
            link.media_backend = resolved.media_backend;
            download("fixture", &ffmpeg, &config, &link, &tx, source)
        } else {
            let resolved = media::probe(&ytdlp, &url, &config, Some(&referer)).unwrap();
            link.levels = resolved.levels;
            media::download("fixture", &ytdlp, &ffmpeg, &config, &link, &tx)
        };
        if std::env::var_os("JIUDOWN_AUDIO_CHANGED").is_some() {
            assert!(result.unwrap_err().contains("音频格式或声道已变化"));
            assert!(fs::read_dir(&config.download_dir).unwrap().next().is_none());
        } else {
            println!("JIUDOWN_OUTPUT {}", result.unwrap().display());
        }
    }
}
