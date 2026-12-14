mod keys;
mod master;
mod playlist;
mod transfer;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::Sender,
};

use super::{Event, Resolved, media, segments::Failure};
use crate::model::{Config, Link};

pub(super) fn probe(link: &Link, config: &Config) -> Result<Resolved, String> {
    playlist::probe(link, config)
}

pub(super) fn download(
    id: &str,
    ytdlp: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
) -> Result<PathBuf, String> {
    match transfer::download(id, ffmpeg, config, link, events) {
        Ok(path) => Ok(path),
        Err(Failure::Transfer(error)) => Err(error),
        Err(Failure::Unsupported(error)) => {
            media::retry_selected(id, ytdlp, ffmpeg, config, link, events, &error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MediaBackend, PageResource};

    #[test]
    #[ignore = "run with tools/verify_hls.py and bundled media binaries"]
    fn media_fixture() {
        let env = |key: &str| std::env::var(key).unwrap_or_else(|_| panic!("missing {key}"));
        let url = env("JIUDOWN_HLS_URL");
        let mut link = Link::new(url.clone(), env("JIUDOWN_HLS_FORMAT").parse().unwrap());
        let config = Config {
            download_dir: env("JIUDOWN_HLS_OUT"),
            ..Config::default()
        };
        let ffmpeg = PathBuf::from(env("JIUDOWN_HLS_FFMPEG"));
        let ytdlp = PathBuf::from(env("JIUDOWN_HLS_YTDLP"));
        let referer = env("JIUDOWN_HLS_REFERER");
        link.page_resource = Some(PageResource {
            category: None,
            url: url.clone(),
            name: "fixture".to_owned(),
            kind: "video".to_owned(),
            referer: referer.clone(),
            selected: true,
        });
        let native = env("JIUDOWN_HLS_ENGINE") == "native";
        let resolved = if native {
            let event = crate::core::resolver::resolve(crate::core::resolver::Request {
                link: link.clone(),
                config: config.clone(),
                ytdlp: ffmpeg.with_extension("absent"),
            });
            let Event::Resolved(id, result) = event else {
                panic!("expected a media resolution")
            };
            assert_eq!(id, link.id);
            assert!(
                result
                    .as_ref()
                    .is_ok_and(|data| data.media_backend == MediaBackend::Hls),
                "{:?}",
                result.as_ref().err()
            );
            result
        } else {
            media::probe(&ytdlp, &url, &config, Some(&referer))
        };
        let resolved = resolved.unwrap();
        if std::env::var_os("JIUDOWN_HLS_PROBE_ONLY").is_some() {
            let labels: Vec<_> = resolved
                .levels
                .iter()
                .map(|level| level.label.as_str())
                .collect();
            println!("JIUDOWN_HLS_LEVELS {labels:?}");
            return;
        }
        link.levels = resolved.levels;
        link.media_backend = resolved.media_backend;
        let height: u32 = env("JIUDOWN_HLS_HEIGHT").parse().unwrap();
        if native || !link.audio() || height != 0 {
            link.quality_index = link
                .levels
                .iter()
                .position(|level| level.height == height)
                .expect("variant");
        }
        link.channel_index = env("JIUDOWN_HLS_CHANNEL").parse().unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let result = if native {
            // The absent fallback binary makes launching yt-dlp a test failure.
            download(
                "fixture",
                &ffmpeg.with_extension("absent"),
                &ffmpeg,
                &config,
                &link,
                &tx,
            )
        } else {
            media::download("fixture", &ytdlp, &ffmpeg, &config, &link, &tx)
        };
        if std::env::var_os("JIUDOWN_HLS_EXPECT_RANGE_ERROR").is_some() {
            assert!(result.unwrap_err().contains("字节范围不匹配"));
            assert_eq!(std::fs::read_dir(&config.download_dir).unwrap().count(), 0);
            return;
        }
        if let Ok(reason) = std::env::var("JIUDOWN_HLS_EXPECT_ERROR") {
            let detail = result.unwrap_err();
            assert!(detail.contains(&reason), "{detail}");
            assert_eq!(std::fs::read_dir(&config.download_dir).unwrap().count(), 0);
            return;
        }
        let destination = result.unwrap();
        println!("JIUDOWN_OUTPUT {}", destination.display());
    }
}
