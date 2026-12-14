mod indexed;
mod manifest;
mod template;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use crate::{
    http_asset,
    model::{Config, Link, MediaBackend},
};

use super::{
    Event, Resolved, media,
    segments::{Failure, Track, Transfer},
    transcode,
};

pub(super) fn probe(link: &Link, config: &Config) -> Result<Resolved, String> {
    let http = http_asset::client(config, Duration::from_secs(12))?;
    let parsed = manifest::load(&http, link)?;
    let levels = if parsed.video.is_empty() {
        parsed
            .audio
            .iter()
            .map(manifest::Representation::level)
            .collect()
    } else {
        parsed
            .video
            .iter()
            .map(manifest::Representation::level)
            .collect()
    };
    Ok(Resolved {
        title: parsed.title,
        levels,
        images: Vec::new(),
        media_backend: MediaBackend::Dash,
    })
}

pub(super) fn download(
    id: &str,
    ytdlp: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
) -> Result<PathBuf, String> {
    match download_native(id, ffmpeg, config, link, events) {
        Ok(path) => Ok(path),
        Err(Failure::Transfer(error)) => Err(error),
        Err(Failure::Unsupported(error)) => {
            media::retry_selected(id, ytdlp, ffmpeg, config, link, events, &error)
        }
    }
}

fn download_native(
    id: &str,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
) -> Result<PathBuf, Failure> {
    if !crate::runtime::available(ffmpeg) {
        return Err(Failure::Transfer(
            "转换 DASH 输出需要 FFmpeg，可通过顶部的「安装」补齐".to_owned(),
        ));
    }
    let http = http_asset::client(config, Duration::from_secs(30)).map_err(Failure::Transfer)?;
    let parsed = manifest::load(&http, link).map_err(Failure::Transfer)?;
    let audio_only = link.audio()
        || parsed.video.is_empty() && link.levels.first().is_some_and(|level| level.height == 0);
    let video = if audio_only {
        None
    } else {
        let selected = link
            .levels
            .get(link.quality_index)
            .ok_or_else(|| Failure::Transfer("请重新选择 DASH 画质".to_owned()))?;
        let representation = parsed
            .video
            .into_iter()
            .find(|rep| rep.id == selected.selector && rep.level().label == selected.label)
            .ok_or_else(|| {
                Failure::Transfer("DASH 清单已更新，无法确认所选档位，请重新解析".to_owned())
            })?;
        Some(representation.into_track(&http, link)?)
    };
    let audio = parsed
        .audio
        .map(|representation| representation.into_track(&http, link))
        .transpose()?;
    if audio_only && audio.is_none() {
        return Err(Failure::Transfer("DASH 清单没有可下载音轨".to_owned()));
    }
    let count = [&video, &audio]
        .into_iter()
        .flatten()
        .map(Track::part_count)
        .sum();
    let mut transfer = Transfer::new(&http, link, "DASH", config.speed_limit, events, id, count);
    let output = Path::new(&config.download_dir);
    fs::create_dir_all(output)?;
    let video_path = output.join(format!(".jiudown-{id}-video.m4s"));
    let audio_path = output.join(format!(".jiudown-{id}-audio.m4s"));
    let temporary = output.join(format!(".jiudown-{id}.{}", link.format()));
    let target = output.join(format!("DASH-{id}.{}", link.format()));
    let result = (|| {
        for (track, path) in [(&video, &video_path), (&audio, &audio_path)] {
            if let Some(track) = track {
                transfer.write_file(path, track)?;
            }
        }
        transcode::mux_tracks(
            ffmpeg,
            video.as_ref().map(|_| video_path.as_path()),
            audio.as_ref().map(|_| audio_path.as_path()),
            &temporary,
            link,
            false,
        )
        .map_err(Failure::Transfer)?;
        fs::rename(&temporary, &target)?;
        Ok(target)
    })();
    for path in [&video_path, &audio_path, &temporary] {
        let _ = fs::remove_file(path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::{media, resolver},
        model::PageResource,
    };

    #[test]
    #[ignore = "run tools/verify_dash.py with FFmpeg and an HTTP fixture"]
    fn media_fixture() {
        let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("missing {name}"));
        let url = env("JIUDOWN_DASH_URL");
        let referer = env("JIUDOWN_DASH_REFERER");
        let mut link = Link::new(url.clone(), env("JIUDOWN_DASH_FORMAT").parse().unwrap());
        link.page_resource = Some(PageResource {
            category: None,
            url: url.clone(),
            name: "fixture".to_owned(),
            kind: "video".to_owned(),
            referer: referer.clone(),
            selected: true,
        });
        let config = Config {
            download_dir: env("JIUDOWN_DASH_OUT"),
            ..Config::default()
        };
        let ffmpeg = PathBuf::from(env("JIUDOWN_DASH_FFMPEG"));
        let ytdlp = PathBuf::from(env("JIUDOWN_DASH_YTDLP"));
        let engine = env("JIUDOWN_DASH_ENGINE");
        let native = engine != "ytdlp";
        let resolved = if native {
            let event = resolver::resolve(resolver::Request {
                link: link.clone(),
                config: config.clone(),
                ytdlp: ytdlp.with_extension("absent"),
            });
            let Event::Resolved(id, result) = event else {
                panic!("expected a DASH resolution")
            };
            assert_eq!(id, link.id);
            result.unwrap()
        } else {
            media::probe(&ytdlp, &url, &config, Some(&referer)).unwrap()
        };
        if native {
            assert_eq!(resolved.media_backend, MediaBackend::Dash);
            if std::env::var_os("JIUDOWN_DASH_PROBE_ONLY").is_some() {
                let heights: Vec<_> = resolved.levels.iter().map(|level| level.height).collect();
                println!("JIUDOWN_DASH_HEIGHTS {heights:?}");
                return;
            }
            let expected =
                std::env::var("JIUDOWN_DASH_HEIGHTS").unwrap_or_else(|_| "360,180".to_owned());
            let expected: Vec<u32> = expected
                .split(',')
                .map(|value| value.parse().unwrap())
                .collect();
            assert_eq!(
                resolved
                    .levels
                    .iter()
                    .map(|level| level.height)
                    .collect::<Vec<_>>(),
                expected
            );
        }
        link.levels = resolved.levels;
        link.media_backend = resolved.media_backend;
        if !link.audio() {
            link.quality_index = link
                .levels
                .iter()
                .position(|level| level.height == 180)
                .unwrap();
        }
        link.channel_index = 0;
        let (events, _rx) = std::sync::mpsc::channel();
        let output = if native {
            let fallback = if engine == "fallback" {
                ytdlp
            } else {
                ytdlp.with_extension("absent")
            };
            download("fixture", &fallback, &ffmpeg, &config, &link, &events)
        } else {
            media::download("fixture", &ytdlp, &ffmpeg, &config, &link, &events)
        };
        if let Ok(expected) = std::env::var("JIUDOWN_DASH_EXPECT_ERROR") {
            assert!(output.unwrap_err().contains(&expected));
            assert!(
                !Path::new(&config.download_dir).exists()
                    || fs::read_dir(&config.download_dir).unwrap().next().is_none()
            );
            return;
        }
        println!("JIUDOWN_OUTPUT {}", output.unwrap().display());
    }
}
