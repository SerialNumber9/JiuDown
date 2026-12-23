use super::gallery::{is_image_url, push_unique};
use super::transcode::convert_output;
use super::{Event, Resolved, TaskPatch, empty_patch, friendly, worker_command};
use crate::browser_choice::SessionIssue;
use crate::model::{Config, Level, Link, MediaBackend};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

pub(super) fn retry_selected(
    id: &str,
    ytdlp: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    events: &Sender<Event>,
    error: &str,
) -> Result<PathBuf, String> {
    if !crate::runtime::available(ytdlp) {
        return Err(format!("{error}，请安装兼容媒体组件后重试"));
    }
    let referer = link
        .page_resource
        .as_ref()
        .map(|resource| resource.referer.as_str());
    let resolved = probe(ytdlp, &link.url, config, referer)?;
    let mut fallback = link.clone();
    fallback.media_backend = resolved.media_backend;
    fallback.quality_index = if !link.audio() {
        match link
            .levels
            .get(link.quality_index)
            .filter(|level| level.height > 0)
        {
            Some(selected) => resolved
                .levels
                .iter()
                .position(|level| level.label == selected.label)
                .ok_or_else(|| {
                    format!("兼容模式无法确认所选的 {} 档位，请重新解析", selected.label)
                })?,
            None => 0,
        }
    } else {
        0
    };
    fallback.levels = resolved.levels;
    download(id, ytdlp, ffmpeg, config, &fallback, events)
}

fn root_command(exe: &Path, url: &str, config: &Config, referer: Option<&str>) -> Command {
    let mut command = worker_command(exe);
    command.args(["--ignore-config", "--no-warnings"]);
    if let Some(referer) = referer.filter(|referer| !referer.is_empty()) {
        command.args(["--referer", referer]);
    }
    if !config.proxy.is_empty() {
        command.arg("--proxy").arg(&config.proxy);
    }
    if config.cookie_browser != "不使用" {
        command
            .arg("--cookies-from-browser")
            .arg(&config.cookie_browser);
    }
    if url::Url::parse(url).is_ok_and(|url| crate::routing::selected_x_video(&url)) {
        command.arg("--no-playlist");
    } else {
        command
            .arg("--playlist-end")
            .arg(config.playlist_limit.to_string());
    }
    command
}

pub(super) fn probe(
    exe: &Path,
    url: &str,
    config: &Config,
    referer: Option<&str>,
) -> Result<Resolved, String> {
    let (mut result, used_public_fallback) =
        with_browser_fallback(config, |cfg| probe_once(exe, url, cfg, referer))?;
    if used_public_fallback {
        result.media_backend = MediaBackend::PublicCompatibility;
    }
    Ok(result)
}

fn public_config(config: &Config) -> Config {
    Config {
        cookie_browser: "不使用".into(),
        ..config.clone()
    }
}

fn with_browser_fallback<T>(
    config: &Config,
    run: impl Fn(&Config) -> Result<T, String>,
) -> Result<(T, bool), String> {
    match run(config) {
        Err(error)
            if config.cookie_browser != "不使用" && SessionIssue::from_error(&error).is_some() =>
        {
            run(&public_config(config))
                .map(|value| (value, true))
                .map_err(|_| error)
        }
        first => first.map(|value| (value, false)),
    }
}

fn probe_once(
    exe: &Path,
    url: &str,
    config: &Config,
    referer: Option<&str>,
) -> Result<Resolved, String> {
    let mut command = root_command(&crate::runtime::prepare(exe)?, url, config, referer);
    let _site_cookie_guard = if config.cookie_browser == "不使用" {
        crate::site_cookies::temp_cookie_file_for_url(url)
    } else {
        None
    };
    if let Some(ref cookie_file) = _site_cookie_guard {
        command.arg("--cookies").arg(cookie_file.path());
    }
    command
        .args([
            "--socket-timeout",
            "15",
            "--retries",
            "1",
            "--extractor-retries",
            "1",
        ])
        .args(["--dump-single-json", "--skip-download", "--", url]);
    let output = crate::process::capture(command, None, Duration::from_secs(75), 16 * 1024 * 1024)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if stderr.contains("[netease:") && stderr.contains("No media links found") {
            return Err("该网易云音乐曲目为 VIP/付费或受限内容，请提供已登录网易云音乐的浏览器 Cookie（设置中启用浏览器 Cookie 或 CLI 传入 --cookie-browser）后重试。".to_owned());
        }
        return Err(stderr);
    }
    let info: Value = serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    if url::Url::parse(url).is_ok_and(|url| crate::routing::selected_x_video(&url))
        && !info["formats"].as_array().is_some_and(|formats| {
            formats
                .iter()
                .any(|f| is_video_format(f) && f["url"].as_str().is_some_and(|s| !s.is_empty()))
        })
    {
        return Err("X 没有返回所选视频的可播放格式".to_owned());
    }
    Ok(read_info(&info, url))
}

fn is_video_format(format: &Value) -> bool {
    match format["vcodec"].as_str() {
        Some("none" | "images") => false,
        Some(codec) if !codec.is_empty() => true,
        _ => {
            format["height"].as_u64().is_some_and(|h| h > 0)
                && matches!(format["ext"].as_str(), Some("mp4" | "webm" | "mov" | "mkv"))
        }
    }
}

fn read_info(info: &Value, url: &str) -> Resolved {
    let empty = Vec::new();
    let mut levels: Vec<Level> = info["formats"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|format| is_video_format(format))
        .filter_map(|format| {
            let height = format["height"].as_u64().unwrap_or(0) as u32;
            if height == 0 {
                return None;
            }
            let fps = format["fps"].as_f64().unwrap_or(0.0);
            let label = format!("{}P{}", height, if fps >= 50.0 { " 高帧率" } else { "" });
            Some(Level {
                label,
                selector: format["format_id"].as_str().unwrap_or("").to_owned(),
                height,
            })
        })
        .collect();
    levels.sort_by_key(|level| std::cmp::Reverse(level.height));
    let mut labels = std::collections::HashSet::new();
    levels.retain(|level| labels.insert(level.label.clone()));
    if levels.is_empty() {
        let mut audio_levels: Vec<(u32, Level)> = info["formats"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .filter(|format| {
                !is_video_format(format)
                    && format["url"].as_str().is_some_and(|s| !s.is_empty())
                    && format["format_id"].as_str().is_some_and(|s| !s.is_empty())
            })
            .map(|format| {
                let abr = format["abr"]
                    .as_f64()
                    .or_else(|| format["tbr"].as_f64())
                    .unwrap_or(0.0)
                    .round() as u32;
                let ext = format["ext"].as_str().unwrap_or("audio");
                let fid = format["format_id"].as_str().unwrap_or("");
                let label = if abr > 0 {
                    format!("{abr} kbps ({ext})")
                } else {
                    format!("{fid} ({ext})")
                };
                (
                    abr,
                    Level {
                        label,
                        selector: fid.to_owned(),
                        height: abr,
                    },
                )
            })
            .collect();
        audio_levels.sort_by_key(|(abr, _)| std::cmp::Reverse(*abr));
        let mut audio_labels = std::collections::HashSet::new();
        for (_, level) in audio_levels {
            if audio_labels.insert(level.label.clone()) {
                levels.push(level);
            }
        }
    }
    let images = gallery_entries(info["entries"].as_array().unwrap_or(&empty));
    Resolved {
        title: info["title"].as_str().unwrap_or(url).to_owned(),
        levels,
        images,
        media_backend: Default::default(),
    }
}

fn gallery_entries(entries: &[Value]) -> Vec<Vec<String>> {
    if entries.is_empty() {
        return Vec::new();
    }
    let mut images = Vec::new();
    for entry in entries {
        let mut candidates: Vec<String> = entry["url"]
            .as_str()
            .filter(|url| is_image_url(url))
            .map(str::to_owned)
            .into_iter()
            .collect();
        if let Some(formats) = entry["formats"].as_array() {
            for format in formats {
                if let Some(url) = format["url"].as_str().filter(|url| is_image_url(url)) {
                    push_unique(&mut candidates, url.to_owned());
                }
            }
        }
        if !candidates.is_empty() {
            images.push(candidates);
        }
    }
    if images.len() > 1 { images } else { Vec::new() }
}

pub(super) fn download(
    id: &str,
    exe: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let run = |cfg: &Config| download_once(id, exe, ffmpeg, cfg, link, tx);
    if link.media_backend == MediaBackend::PublicCompatibility {
        return run(&public_config(config));
    }
    with_browser_fallback(config, run)
        .map(|(path, _)| path)
        .map_err(|error| {
            SessionIssue::from_error(&error)
                .map_or(error, |issue| issue.message(&config.cookie_browser))
        })
}

fn download_once(
    id: &str,
    exe: &Path,
    ffmpeg: &Path,
    config: &Config,
    link: &Link,
    tx: &Sender<Event>,
) -> Result<PathBuf, String> {
    let out_dir = PathBuf::from(&config.download_dir);
    fs::create_dir_all(&out_dir).map_err(|error| error.to_string())?;
    let direct = link.format() == "mp4" || link.audio();
    let template = out_dir.join("%(title).120B.%(ext)s");
    let referer = link
        .page_resource
        .as_ref()
        .map(|resource| resource.referer.as_str());
    let mut command = root_command(&crate::runtime::prepare(exe)?, &link.url, config, referer);
    let _site_cookie_guard = if config.cookie_browser == "不使用" {
        crate::site_cookies::temp_cookie_file_for_url(&link.url)
    } else {
        None
    };
    if let Some(ref cookie_file) = _site_cookie_guard {
        command.arg("--cookies").arg(cookie_file.path());
    }
    let ffmpeg_path = crate::runtime::prepare(ffmpeg)?;
    command
        .arg("--newline")
        .arg("--progress")
        .arg("--continue")
        .arg("--retries")
        .arg("3")
        .arg("--ffmpeg-location")
        .arg(&ffmpeg_path)
        .arg("-f")
        .arg(link.selector())
        .arg("-o")
        .arg(&template);
    if link.format() == "mp4" {
        command.arg("--merge-output-format").arg("mp4");
    }
    if config.speed_limit > 0 {
        command
            .arg("--limit-rate")
            .arg(format!("{}K", config.speed_limit));
    }
    apply_youtube_acceleration(&mut command, &link.url, config);
    apply_audio_export(&mut command, link);
    if config.download_subtitles {
        command.args(["--write-subs", "--write-auto-subs", "--sub-format", "srt/best"]);
    }
    if config.embed_thumbnail && !link.audio() {
        command.arg("--embed-thumbnail");
    }
    command
        .arg("--print")
        .arg("after_move:filepath")
        .args(["--", &link.url]);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child.stdout.take().ok_or("stdout")?;
    let stderr = child.stderr.take().ok_or("stderr")?;
    let (line_tx, line_rx) = mpsc::channel();
    let stdout_tx = line_tx.clone();
    thread::spawn(move || stream_lines(stdout, stdout_tx));
    thread::spawn(move || stream_lines(stderr, line_tx));
    let mut output = String::new();
    let mut error_detail = String::new();
    loop {
        match child.try_wait().map_err(|error| error.to_string())? {
            Some(status) => {
                let _ = child.wait();
                for line in line_rx.try_iter() {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
                for line in line_rx.iter() {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
                if !status.success() {
                    return Err(if error_detail.is_empty() {
                        format!("下载失败（{}）", status)
                    } else {
                        error_detail
                    });
                }
                break;
            }
            None => {
                if let Ok(line) = line_rx.recv_timeout(Duration::from_millis(30)) {
                    capture_line(id, &line, &mut output, &mut error_detail, tx);
                }
            }
        }
    }
    let final_path = if output.is_empty() {
        out_dir
    } else {
        PathBuf::from(output)
    };
    if direct {
        return Ok(final_path);
    }
    convert_output(&final_path, &ffmpeg_path, link, id, tx)
}

fn apply_audio_export(command: &mut Command, link: &Link) {
    if !link.audio() {
        return;
    }
    let channels = if link.channel_index == 0 {
        "ExtractAudio+ffmpeg_o:-ac 1"
    } else {
        "ExtractAudio+ffmpeg_o:-ac 2"
    };
    command.args(["-x", "--audio-format", link.format()]);
    command.args(["--postprocessor-args", channels]);
}

fn is_youtube_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|parsed| {
        let host = parsed.host_str().unwrap_or_default();
        crate::routing::host_matches(host, "youtube.com")
            || crate::routing::host_matches(host, "youtu.be")
    })
}

fn apply_youtube_acceleration(command: &mut Command, url: &str, config: &Config) {
    if is_youtube_url(url) && config.speed_limit == 0 {
        command.args([
            "-N",
            "8",
            "--http-chunk-size",
            "10M",
            "--retries",
            "5",
            "--fragment-retries",
            "5",
        ]);
    }
}

fn stream_lines<R: Read + Send + 'static>(reader: R, tx: Sender<String>) {
    for line in BufReader::new(reader).lines().map_while(Result::ok) {
        if tx.send(line).is_err() {
            break;
        }
    }
}

fn capture_line(
    id: &str,
    line: &str,
    output: &mut String,
    error_detail: &mut String,
    tx: &Sender<Event>,
) {
    if let Some(patch) = parse_progress(line) {
        let _ = tx.send(Event::Progress(id.to_owned(), patch));
    } else if Path::new(line).is_absolute() && !line.starts_with('[') {
        *output = line.to_owned();
    } else if line.contains("ERROR") {
        *error_detail = friendly(line.to_owned());
    }
}

fn parse_progress(line: &str) -> Option<TaskPatch> {
    if !line.starts_with("[download]") || !line.contains('%') {
        return None;
    }
    let percent = line
        .split_whitespace()
        .find_map(|word| word.strip_suffix('%')?.parse::<f32>().ok())?
        / 100.0;
    let size = line
        .split(" of ")
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .unwrap_or("")
        .to_owned();
    let speed = line
        .split("at ")
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .unwrap_or("")
        .to_owned();
    Some(TaskPatch {
        progress: Some(percent.clamp(0.0, 1.0)),
        size: if size.is_empty() { None } else { Some(size) },
        speed: if speed.is_empty() { None } else { Some(speed) },
        ..empty_patch()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_export_sets_format_and_channels() {
        for (index, format) in [(2, "mp3"), (3, "wav")] {
            for channel in 0..=1 {
                let mut link = Link::new("https://example.com/video".into(), index);
                link.channel_index = channel;
                let mut command = Command::new("yt-dlp");
                apply_audio_export(&mut command, &link);
                let args: Vec<_> = command.get_args().collect();
                let expected = format!("ExtractAudio+ffmpeg_o:-ac {}", channel + 1);
                assert_eq!(
                    args,
                    ["-x", "--audio-format", format, "--postprocessor-args", &expected]
                );
            }
        }
        let mut command = Command::new("yt-dlp");
        apply_audio_export(&mut command, &Link::new("https://example.com/video".into(), 0));
        assert_eq!(command.get_args().count(), 0);
    }

    #[test]
    fn unreadable_session_retries_public_once_without_mutating_settings() {
        use std::cell::RefCell;
        let config = Config {
            cookie_browser: "edge".into(),
            proxy: "http://localhost:1111".into(),
            ..Config::default()
        };
        let locked = "ERROR: Could not copy Chrome cookie database. See issue 7271";
        let attempts = RefCell::new(Vec::new());
        let result = with_browser_fallback(&config, |cfg| {
            attempts.borrow_mut().push(cfg.cookie_browser.clone());
            assert_eq!(cfg.proxy, config.proxy);
            if cfg.cookie_browser == "edge" {
                Err(locked.to_owned())
            } else {
                Ok(42)
            }
        });
        assert_eq!(result, Ok((42, true)));
        assert_eq!(attempts.into_inner(), ["edge", "不使用"]);
        assert_eq!(config.cookie_browser, "edge");
        let result: Result<((), bool), _> = with_browser_fallback(&config, |cfg| {
            Err(if cfg.cookie_browser == "edge" {
                locked
            } else {
                "Video #1 is unavailable"
            }
            .into())
        });
        assert_eq!(result.unwrap_err(), locked);
    }

    #[test]
    fn unrelated_errors_and_successful_sessions_do_not_retry() {
        let config = Config {
            cookie_browser: "edge".into(),
            ..Config::default()
        };
        for result in [Ok(1), Err("network timeout".to_owned())] {
            assert_eq!(
                with_browser_fallback(&config, |cfg| {
                    assert_eq!(cfg.cookie_browser, "edge");
                    result.clone()
                }),
                result.map(|v| (v, false))
            );
        }
    }

    #[test]
    fn progress_line_becomes_patch() {
        let patch = parse_progress("[download]  42.5% of 10.00MiB at 2.00MiB/s ETA 00:03")
            .expect("progress");
        assert_eq!(patch.progress, Some(0.425));
        assert_eq!(patch.size.as_deref(), Some("10.00MiB"));
        assert_eq!(patch.speed.as_deref(), Some("2.00MiB/s"));
    }

    #[test]
    fn numbered_x_links_select_one_attachment_and_keep_http_video_levels() {
        let url = "https://x.com/example/status/123/video/2";
        let command = root_command(Path::new("yt-dlp.exe"), url, &Config::default(), None);
        assert!(command.get_args().any(|arg| arg == "--no-playlist"));
        assert!(!command.get_args().any(|arg| arg == "--playlist-end"));
        let info = serde_json::json!({"formats":[
            {"ext":"mp4","format_id":"http-700","width":320,"height":568,"url":"https://example.org/v.mp4"},
            {"ext":"m4a","vcodec":"none","height":200,"format_id":"audio"},
            {"ext":"jpg","height":720,"format_id":"poster"}
        ]});
        let resolved = read_info(&info, url);
        assert_eq!(resolved.levels.len(), 1);
        assert_eq!(resolved.levels[0].selector, "http-700");
    }

    #[test]
    fn youtube_acceleration_applies_only_when_unthrottled() {
        let unthrottled = Config::default();
        for url in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ",
        ] {
            let mut command = Command::new("yt-dlp.exe");
            apply_youtube_acceleration(&mut command, url, &unthrottled);
            let args: Vec<_> = command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert_eq!(
                args,
                vec![
                    "-N",
                    "8",
                    "--http-chunk-size",
                    "10M",
                    "--retries",
                    "5",
                    "--fragment-retries",
                    "5",
                ]
            );
        }

        let throttled = Config {
            speed_limit: 512,
            ..Config::default()
        };
        let mut command = Command::new("yt-dlp.exe");
        apply_youtube_acceleration(
            &mut command,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            &throttled,
        );
        assert_eq!(command.get_args().count(), 0);

        let mut command = Command::new("yt-dlp.exe");
        apply_youtube_acceleration(
            &mut command,
            "https://www.bilibili.com/video/BV1xx411c7mD",
            &unthrottled,
        );
        assert_eq!(command.get_args().count(), 0);
    }
}
