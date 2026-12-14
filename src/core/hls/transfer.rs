use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    time::Duration,
};

use m3u8_rs::Playlist;
use reqwest::blocking::Client;
use url::Url;

use crate::{
    core::{
        Event,
        segments::{Failure, Track, Transfer, resource_url},
        transcode,
    },
    http_asset,
    model::{Config, Link},
};

use super::{master::Selection, playlist};

pub(super) fn download(
    id: &str,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
) -> Result<PathBuf, Failure> {
    if link.format() != "mp3" && !crate::runtime::available(ffmpeg) {
        return Err(Failure::Transfer(
            "转换 HLS 输出需要 FFmpeg，可通过顶部的「安装」补齐".to_owned(),
        ));
    }
    let index = if link.audio() { 0 } else { link.quality_index };
    let level = link
        .levels
        .get(index)
        .ok_or_else(|| Failure::Transfer("请重新选择 HLS 画质".to_owned()))?;
    let mut selection = Selection::decode(&level.selector).map_err(Failure::Transfer)?;
    if link.audio() && selection.audio.is_none() {
        selection.audio = selection.audio_export;
    }
    let http = http_asset::client(config, Duration::from_secs(30)).map_err(Failure::Transfer)?;
    let main = if link.audio() && selection.audio.is_some() {
        None
    } else {
        Some(load_track(&http, link, &selection.main)?)
    };
    let audio = selection
        .audio
        .as_deref()
        .map(|address| load_track(&http, link, address))
        .transpose()?;
    if let (Some(video), Some(audio)) = (&main, &audio)
        && video.extension() != audio.extension()
    {
        return Err(Failure::Unsupported(
            "混合封装的 HLS 音视频轨需要兼容模式".to_owned(),
        ));
    }
    let output = Path::new(&config.download_dir);
    fs::create_dir_all(output)?;
    let main_path = main
        .as_ref()
        .map(|track| output.join(format!(".jiudown-{id}.{}", track.extension())));
    let audio_path = audio
        .as_ref()
        .map(|track| output.join(format!(".jiudown-{id}-audio.{}", track.extension())));
    let temporary = output.join(format!(".jiudown-{id}.{}", link.format()));
    let target = output.join(format!("HLS-{id}.{}", link.format()));
    let result = (|| {
        let count = [&main, &audio]
            .into_iter()
            .flatten()
            .map(Track::part_count)
            .sum();
        let mut transfer = Transfer::new(&http, link, "HLS", config.speed_limit, events, id, count);
        let mut packed = None;
        for (track, path) in [(&main, &main_path), (&audio, &audio_path)] {
            if let Some((track, path)) = track.as_ref().zip(path.as_ref())
                && let Some(format) = transfer.write_file(path, track)?
            {
                if main.is_some() && audio.is_some() {
                    return Err(Failure::Unsupported(
                        "独立裸音频与视频同步需要兼容模式".to_owned(),
                    ));
                }
                packed = Some((format, path));
            }
        }
        if let Some((format, path)) = packed {
            let channels = if link.channel_index == 0 { 1 } else { 2 };
            if link.format() == "mp3" && format.direct_mp3(channels) {
                fs::rename(path, &temporary)?;
            } else {
                transcode::convert_audio(
                    path,
                    &temporary,
                    ffmpeg,
                    link,
                    format.demuxer(),
                    format.mp3_channels(),
                )
                .map_err(Failure::Transfer)?;
            }
        } else if let Some(path) = &audio_path {
            transcode::mux_tracks(
                ffmpeg,
                main_path.as_deref(),
                Some(path),
                &temporary,
                link,
                true,
            )
            .map_err(Failure::Transfer)?;
        } else if let Some(path) = &main_path {
            transcode::convert_output(path, ffmpeg, link, id, events).map_err(Failure::Transfer)?;
        }
        fs::rename(&temporary, &target)?;
        Ok(target)
    })();
    for path in [&main_path, &audio_path].into_iter().flatten() {
        let _ = fs::remove_file(path);
    }
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn load_track(client: &Client, link: &Link, address: &str) -> Result<Track, Failure> {
    let url = Url::parse(address).map_err(|_| Failure::Transfer("无效的 HLS 档位".to_owned()))?;
    let url = resource_url(&url, address).map_err(Failure::Transfer)?;
    let (base, loaded) = playlist::load(client, &url, link).map_err(Failure::Unsupported)?;
    let Playlist::MediaPlaylist(list) = loaded.playlist else {
        return Err(Failure::Unsupported(
            "嵌套 HLS 主清单需要兼容模式".to_owned(),
        ));
    };
    playlist::segments(&base, &list, loaded.keys.as_ref()).map_err(Failure::Unsupported)
}
