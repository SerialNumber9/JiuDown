use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    sync::mpsc::Receiver,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use crate::{
    core::{self, Event, Resolved},
    model::{Config, FORMATS, Link, PageResource, State, Task},
    paths,
};

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for byte in input.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

fn decode_legacy_link(candidate: &str) -> Option<String> {
    let lower = candidate.to_ascii_lowercase();
    let decoded = if lower.starts_with("thunder://") {
        let raw = decode_base64(&candidate["thunder://".len()..])?;
        let text = String::from_utf8(raw).ok()?;
        text.strip_prefix("AA")?.strip_suffix("ZZ")?.to_owned()
    } else if lower.starts_with("qqdl://") {
        let raw = decode_base64(&candidate["qqdl://".len()..])?;
        String::from_utf8(raw).ok()?
    } else if lower.starts_with("flashget://") {
        let payload = candidate["flashget://".len()..]
            .split('&')
            .next()
            .unwrap_or("");
        let raw = decode_base64(payload)?;
        let text = String::from_utf8(raw).ok()?;
        text.strip_prefix("[FLASHGET]")?
            .strip_suffix("[FLASHGET]")?
            .to_owned()
    } else {
        return None;
    };
    let parsed = url::Url::parse(decoded.trim()).ok()?;
    matches!(
        parsed.scheme(),
        "http" | "https" | "magnet" | "ftp" | "ftps" | "rtmp" | "rtmps" | "rtsp" | "mms"
    )
    .then(|| parsed.into())
}

fn normalize_ipfs(candidate: &str) -> Option<String> {
    let lower = candidate.to_ascii_lowercase();
    if lower.starts_with("ipfs://") {
        let rest = candidate["ipfs://".len()..].trim_start_matches('/');
        if !rest.is_empty() {
            return Some(format!("https://ipfs.io/ipfs/{rest}"));
        }
    } else if lower.starts_with("ipns://") {
        let rest = candidate["ipns://".len()..].trim_start_matches('/');
        if !rest.is_empty() {
            return Some(format!("https://ipfs.io/ipns/{rest}"));
        }
    }
    None
}

fn first_url(line: &str) -> Option<String> {
    let cleaned: String = line
        .chars()
        .filter(|c| !matches!(c, '\u{200B}'..='\u{200D}' | '\u{FEFF}'))
        .collect();
    for word in cleaned.split_whitespace() {
        let candidate = word
            .trim_matches(|c: char| matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']'));
        let candidate = candidate.trim_end_matches(".,;:!?)]}'”’");
        if let Some(decoded) = decode_legacy_link(candidate) {
            return Some(decoded);
        }
        if let Some(gateway) = normalize_ipfs(candidate) {
            return Some(gateway);
        }
        if let Ok(url) = url::Url::parse(candidate) {
            if matches!(
                url.scheme(),
                "http" | "https" | "magnet" | "ftp" | "ftps" | "rtmp" | "rtmps" | "rtsp" | "mms"
            ) {
                return Some(url.to_string());
            }
        } else if candidate.starts_with("www.") {
            if let Ok(url) = url::Url::parse(&format!("https://{candidate}")) {
                return Some(url.to_string());
            }
        }
    }
    if let Some(start) = cleaned.find("BV") {
        let id: String = cleaned[start..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if id.len() == 12 {
            return Some(format!("https://www.bilibili.com/video/{id}"));
        }
    }
    if let Some(start) = cleaned.to_ascii_lowercase().find("av") {
        let id: String = cleaned[start + 2..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if id.len() >= 4 {
            return Some(format!("https://www.bilibili.com/video/av{id}"));
        }
    }
    None
}

fn preferred_quality(levels: &[crate::model::Level], preferred: &str) -> usize {
    levels
        .iter()
        .position(|level| level.label == preferred)
        .or_else(|| {
            preferred
                .trim_end_matches('P')
                .parse::<u32>()
                .ok()
                .and_then(|wanted| {
                    levels
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, level)| level.height.abs_diff(wanted))
                        .map(|(index, _)| index)
                })
        })
        .unwrap_or(0)
}

fn load_records() -> Vec<String> {
    fs::read_to_string(paths::data().join("records.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_records(records: &[String]) {
    let data = paths::data();
    let _ = fs::create_dir_all(&data);
    if let Ok(text) = serde_json::to_string_pretty(records) {
        let _ = fs::write(data.join("records.json"), text);
    }
}

const COPYRIGHT_NOTICE: &str = "Only save or reuse content you are authorized to use. Check copyright and license terms before keeping any resource.";

pub fn fetch_page(text: &str, dynamic: bool, out: Option<&str>) -> Result<Value, String> {
    let url = normalize_url(text)?;
    let config = core::load_config();
    let content = core::fetch_text(&url, &config)?;
    let path = PathBuf::from(out.unwrap_or_else(|| "page.html"));
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
    }
    fs::write(&path, content.as_bytes()).map_err(|e| e.to_string())?;
    let mut result = read_page(&url, dynamic)?;
    if let Some(obj) = result.as_object_mut() {
        obj.insert("content_file".to_owned(), json!(path.to_string_lossy()));
        obj.insert("content_bytes".to_owned(), json!(content.len()));
        obj.insert("copyright_notice".to_owned(), json!(COPYRIGHT_NOTICE));
    }
    Ok(result)
}

pub fn read_page(text: &str, dynamic: bool) -> Result<Value, String> {
    let url = normalize_url(text)?;
    let mut config = core::load_config();
    config.scrape_dynamic = dynamic;
    let manifest = crate::scrape::probe(&url, &config)?;
    Ok(json!({
        "url": url,
        "title": manifest.title,
        "resources": manifest.resources,
        "truncated": manifest.truncated,
        "dynamic": dynamic,
        "copyright_notice": COPYRIGHT_NOTICE,
    }))
}

pub fn normalize_url(text: &str) -> Result<String, String> {
    first_url(text).ok_or_else(|| "invalid_url: no supported URL found".to_owned())
}

pub fn doctor() -> Value {
    let bin = paths::bin();
    let required = [
        "yt-dlp.exe",
        "ffmpeg.exe",
        "ffprobe.exe",
        "jiudown-scrape.exe",
        "jiudown-bt.exe",
    ];
    let mut missing = Vec::new();
    for name in required {
        if !bin.join(name).is_file() {
            missing.push(name.to_owned());
        }
    }
    if crate::runtime::managed() && !paths::exe_dir().join("jiudown-cli.exe").is_file() {
        missing.push("jiudown-cli.exe".to_owned());
    }
    json!({
        "root": paths::root().to_string_lossy(),
        "bin": bin.to_string_lossy(),
        "data": paths::data().to_string_lossy(),
        "download_dir": Config::default().download_dir,
        "runtime": if crate::runtime::managed() { "native-lazy" } else { "native" },
        "fully_installed": missing.is_empty(),
        "ok": missing.is_empty() || crate::runtime::managed(),
        "missing": missing,
    })
}

pub fn config_show(config: &Config) -> Value {
    json!({
        "download_dir": config.download_dir,
        "max_tasks": config.max_tasks,
        "speed_limit": config.speed_limit,
        "proxy": if config.proxy.is_empty() { "" } else { "<set>" },
        "cookie_browser": config.cookie_browser,
        "playlist_limit": config.playlist_limit,
        "default_quality": config.default_quality,
        "default_format": config.default_format,
        "scrape_dynamic": config.scrape_dynamic,
    })
}

pub fn config_set(config: &mut Config, key: &str, value: &str) -> Result<Value, String> {
    match key {
        "download_dir" => config.download_dir = value.to_owned(),
        "max_tasks" => config.max_tasks = value.parse().map_err(|_| "invalid number")?,
        "speed_limit" => config.speed_limit = value.parse().map_err(|_| "invalid number")?,
        "proxy" => config.proxy = value.to_owned(),
        "cookie_browser" => config.cookie_browser = value.to_owned(),
        "playlist_limit" => config.playlist_limit = value.parse().map_err(|_| "invalid number")?,
        "default_quality" => config.default_quality = value.to_owned(),
        "default_format" => {
            if !FORMATS.contains(&value) {
                return Err("format must be mp4, flv, mp3 or wav".to_owned());
            }
            config.default_format = value.to_owned();
        }
        "scrape_dynamic" => config.scrape_dynamic = matches!(value, "1" | "true" | "yes" | "on"),
        _ => return Err(format!("unknown config key: {key}")),
    }
    let core = core::Core::new(std::sync::mpsc::channel().0, config.clone());
    core.save();
    Ok(config_show(config))
}

pub fn records_list() -> Value {
    json!({"records": load_records()})
}

#[derive(Clone)]
pub enum ProbeResult {
    Media {
        title: String,
        levels: Vec<Value>,
        images: usize,
        kind: &'static str,
    },
    Page {
        title: String,
        resources: Vec<Value>,
    },
    Torrent {
        title: String,
        hash: String,
        files: Vec<Value>,
    },
    Direct {
        title: String,
        resource: Option<Value>,
    },
}

pub struct Session {
    core: core::Core,
    rx: Receiver<Event>,
}

impl Session {
    pub fn new(config: Config) -> Self {
        let (tx, rx) = core::events();
        Self {
            core: core::Core::new(tx, config),
            rx,
        }
    }

    pub fn probe(
        &self,
        text: &str,
        scrape_page: bool,
        torrent_file: Option<PathBuf>,
    ) -> Result<ProbeResult, String> {
        let url = normalize_url(text)?;
        let mut link = Link::new(url, 0);
        link.scrape_page = scrape_page;
        link.torrent_file = torrent_file;
        self.core.resolve(&link);
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                return Err("timeout: probe timed out".to_owned());
            }
            match self.rx.recv_timeout(timeout) {
                Ok(Event::Resolved(_, Ok(resolved))) => {
                    return Ok(probe_media(resolved, link.gallery()));
                }
                Ok(Event::PageResolved(_, Ok(manifest))) => {
                    return Ok(ProbeResult::Page {
                        title: manifest.title,
                        resources: manifest
                            .resources
                            .into_iter()
                            .map(|r| serde_json::to_value(r).unwrap())
                            .collect(),
                    });
                }
                Ok(Event::TorrentResolved(_, Ok((title, manifest)))) => {
                    return Ok(ProbeResult::Torrent {
                        title,
                        hash: manifest.hash,
                        files: manifest
                            .files
                            .into_iter()
                            .map(|f| serde_json::to_value(f).unwrap())
                            .collect(),
                    });
                }
                Ok(Event::Resolved(_, Err(error)))
                | Ok(Event::PageResolved(_, Err(error)))
                | Ok(Event::TorrentResolved(_, Err(error))) => return Err(error),
                Ok(Event::Installed(Err(error))) => return Err(error),
                Ok(Event::Progress(_, patch)) if patch.error.is_some() => {
                    return Err(patch.error.unwrap());
                }
                Ok(_) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Err("timeout: probe timed out".to_owned());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("download_failed: event channel closed".to_owned());
                }
            }
        }
    }

    pub fn download_resources(&self, plan: &Value, progress: bool) -> Result<Value, String> {
        let resources = plan["resources"]
            .as_array()
            .ok_or_else(|| "unsupported_selection: resources array is required".to_owned())?;
        if resources.is_empty() {
            return Err("unsupported_selection: no resources kept by the user".to_owned());
        }
        let mut results = Vec::new();
        let mut failures = Vec::new();
        for resource in resources {
            let mut spec = json!({"url": plan["url"].clone()});
            spec["page_resource"] = resource.clone();
            if let Some(value) = plan.get("default_format") {
                spec["default_format"] = value.clone();
            }
            let job_id = uuid::Uuid::new_v4().to_string();
            match self.download_spec(&spec, progress, &job_id) {
                Ok(mut result) => {
                    if let Some(obj) = result.as_object_mut() {
                        obj.insert("resource".to_owned(), resource.clone());
                    }
                    results.push(result);
                }
                Err(error) => failures.push(json!({"resource": resource, "error": error})),
            }
        }
        Ok(json!({
            "state": if failures.is_empty() { "done" } else { "partial" },
            "results": results,
            "failures": failures,
        }))
    }

    pub fn download_spec(
        &self,
        spec: &Value,
        progress: bool,
        job_id: &str,
    ) -> Result<Value, String> {
        let url = normalize_url(
            spec["url"]
                .as_str()
                .ok_or("invalid_url: spec.url is required")?,
        )?;
        let mut link = Link::new(url, 0);
        let config = self.core.config.clone();

        if let Some(value) = spec["default_format"].as_str() {
            link.format_index = FORMATS
                .iter()
                .position(|f| *f == value)
                .ok_or("unsupported_selection: unsupported format")?;
        } else {
            link.format_index = FORMATS
                .iter()
                .position(|f| *f == config.default_format)
                .unwrap_or(0);
        }
        if let Some(index) = spec["channel"].as_u64() {
            link.channel_index = index as usize;
        }

        if let Some(resource) = spec.get("page_resource") {
            let mut parsed: PageResource = serde_json::from_value(resource.clone())
                .map_err(|e| format!("unsupported_selection: {e}"))?;
            parsed.url = normalize_url(&parsed.url)?;
            link.url = parsed.url.clone();
            link.scrape_page = true;
            link.page_resource = Some(parsed);
            link.busy = false;
            link.resolved = true;
        } else if spec["scrape_page"].as_bool().unwrap_or(false) {
            link.scrape_page = true;
        }

        if let Some(path) = spec["torrent_file"].as_str() {
            link.torrent_file = Some(PathBuf::from(path));
        }

        if let Some(select) = spec["select"].as_array() {
            let mut files = Vec::new();
            if let Some(resource) = spec.get("page_resource") {
                let manifest: PageResource = serde_json::from_value(resource.clone()).unwrap();
                let _ = manifest;
                return Err(
                    "unsupported_selection: use page_resource with selected flag".to_owned(),
                );
            }
            for value in select {
                let index = value
                    .as_u64()
                    .ok_or("unsupported_selection: invalid select index")?
                    as usize;
                files.push(index);
            }
            let manifest = self.await_torrent_manifest(&link)?;
            let mut manifest = manifest;
            for file in &mut manifest.files {
                file.selected = files.contains(&file.index);
            }
            if !manifest.files.iter().any(|f| f.selected) {
                return Err("unsupported_selection: no torrent files selected".to_owned());
            }
            link.torrent_manifest = Some(manifest);
        }

        if link.torrent() && link.torrent_manifest.is_none() {
            let manifest = self.await_torrent_manifest(&link)?;
            link.torrent_manifest = Some(manifest);
        } else if !link.torrent()
            && !link.direct_resource()
            && link.levels.is_empty()
            && link.images.is_empty()
        {
            let resolved = self.await_resolved(&link)?;
            link.title = resolved.title;
            link.levels = resolved.levels;
            link.images = resolved.images;
        }

        if let Some(quality) = spec["quality"].as_str() {
            link.quality_index = preferred_quality(&link.levels, quality);
        } else {
            link.quality_index = preferred_quality(&link.levels, &config.default_quality);
        }

        let task = Task::new(link);
        write_job(job_id, &task, "working", json!({}));
        self.core.start(&task);

        let deadline = Instant::now() + Duration::from_secs(3600);
        loop {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                return Err("timeout: download timed out".to_owned());
            }
            match self.rx.recv_timeout(timeout) {
                Ok(Event::Progress(_, patch)) => {
                    let state = match patch.state {
                        Some(State::Done) => Some("done"),
                        Some(State::Failed) => Some("failed"),
                        Some(State::Working) => Some("working"),
                        _ => None,
                    };
                    if progress {
                        let line = json!({
                            "event": "progress", "job_id": job_id,
                            "state": state, "progress": patch.progress,
                            "speed": patch.speed, "size": patch.size,
                            "error": patch.error,
                        });
                        let _ = writeln!(std::io::stderr(), "{line}");
                    }
                    if state == Some("done") || state == Some("failed") {
                        write_job(
                            job_id,
                            &task,
                            state.unwrap(),
                            json!({
                                "progress": patch.progress,
                                "speed": patch.speed,
                                "size": patch.size,
                                "output": patch.output,
                                "error": patch.error,
                            }),
                        );
                        if state == Some("done") {
                            let mut records = load_records();
                            records.push(format!(
                                "{} · {} · {}",
                                task.link.title,
                                task.link.format(),
                                task.link.quality()
                            ));
                            save_records(&records);
                            core::log(&paths::root(), &format!("完成：{}", task.link.title));
                            return Ok(json!({
                                "job_id": job_id,
                                "state": "done",
                                "output": patch.output,
                                "title": task.link.title,
                            }));
                        }
                        let message = patch.error.unwrap_or_else(|| "download_failed".to_owned());
                        core::log(&paths::root(), &format!("失败：{}", task.link.title));
                        return Err(message);
                    }
                }
                Ok(Event::Resolved(_, Err(error)))
                | Ok(Event::PageResolved(_, Err(error)))
                | Ok(Event::TorrentResolved(_, Err(error))) => return Err(error),
                Ok(_) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    return Err("timeout: download timed out".to_owned());
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("download_failed: event channel closed".to_owned());
                }
            }
        }
    }

    fn await_resolved(&self, link: &Link) -> Result<Resolved, String> {
        self.core.resolve(link);
        loop {
            match self.rx.recv() {
                Ok(Event::Resolved(_, Ok(resolved))) => return Ok(resolved),
                Ok(Event::Resolved(_, Err(error))) => return Err(error),
                Ok(Event::PageResolved(_, Err(error))) => return Err(error),
                Ok(Event::TorrentResolved(_, Err(error))) => return Err(error),
                Ok(_) => continue,
                Err(_) => return Err("download_failed: event channel closed".to_owned()),
            }
        }
    }

    fn await_torrent_manifest(&self, link: &Link) -> Result<crate::model::TorrentManifest, String> {
        self.core.resolve(link);
        loop {
            match self.rx.recv() {
                Ok(Event::TorrentResolved(_, Ok((_, manifest)))) => return Ok(manifest),
                Ok(Event::Resolved(_, Err(error)))
                | Ok(Event::PageResolved(_, Err(error)))
                | Ok(Event::TorrentResolved(_, Err(error))) => return Err(error),
                Ok(_) => continue,
                Err(_) => return Err("download_failed: event channel closed".to_owned()),
            }
        }
    }
}

fn probe_media(resolved: Resolved, gallery: bool) -> ProbeResult {
    let kind = if gallery {
        "gallery"
    } else if resolved.levels.is_empty() {
        "direct"
    } else {
        "media"
    };
    ProbeResult::Media {
        title: resolved.title,
        levels: resolved
            .levels
            .into_iter()
            .map(|l| serde_json::to_value(l).unwrap())
            .collect(),
        images: resolved.images.len(),
        kind,
    }
}

fn write_job(id: &str, task: &Task, state: &str, extra: Value) {
    let dir = paths::jobs();
    let _ = fs::create_dir_all(&dir);
    let mut value = json!({
        "job_id": id,
        "state": state,
        "url": task.link.url,
        "title": task.link.title,
        "created_at": now(),
        "updated_at": now(),
    });
    if let Some(obj) = value.as_object_mut() {
        if let Some(map) = extra.as_object() {
            for (key, val) in map {
                obj.insert(key.clone(), val.clone());
            }
        }
    }
    let _ = fs::write(
        dir.join(format!("{id}.json")),
        serde_json::to_string_pretty(&value).unwrap_or_default(),
    );
}

pub fn status(id: Option<&str>) -> Value {
    let dir = paths::jobs();
    if let Some(id) = id {
        if let Ok(text) = fs::read_to_string(dir.join(format!("{id}.json"))) {
            return serde_json::from_str(&text)
                .unwrap_or_else(|_| json!({"job_id": id, "state": "unknown"}));
        }
        return json!({"job_id": id, "state": "not_found"});
    }
    let mut jobs = Vec::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Ok(text) = fs::read_to_string(entry.path()) {
                if let Ok(value) = serde_json::from_str::<Value>(&text) {
                    jobs.push(value);
                }
            }
        }
    }
    json!({"jobs": jobs})
}

pub fn probe_json(result: &ProbeResult) -> Value {
    match result {
        ProbeResult::Media {
            title,
            levels,
            images,
            kind,
        } => json!({
            "kind": kind, "title": title, "levels": levels, "images": images,
        }),
        ProbeResult::Page { title, resources } => {
            let mut data = json!({"kind": "page", "title": title, "resources": resources});
            if let Some(items) = data["resources"].as_array_mut() {
                for item in items {
                    if item["kind"] == "video" && item["url"].as_str().is_some_and(|s| {
                        url::Url::parse(s).is_ok_and(|u| u.path().starts_with("/embed/"))
                    }) {
                        item["selected"] = json!(false);
                        item["kind"] = json!("embed");
                        item["warning"] = json!("Only an embedded player was found. No playable stream or quality list was verified. Check access in the browser.");
                    }
                }
            }
            if data["resources"].as_array().is_some_and(|items| {
                items.iter().any(|r| r["kind"] == "embed")
                    && !items.iter().any(|r| r["kind"] == "video" || r["kind"] == "audio")
            }) {
                data["media_available"] = json!(false);
                data["warning"] = json!("No verified media stream. A poster or embedded player cannot be downloaded as a video. Check browser access or try another public source.");
            }
            data
        }
        ProbeResult::Torrent { title, hash, files } => json!({
            "kind": "torrent", "title": title, "hash": hash, "files": files,
        }),
        ProbeResult::Direct { title, resource } => json!({
            "kind": "direct", "title": title, "resource": resource,
        }),
    }
}

#[allow(dead_code)]
fn _unused() -> HashMap<String, String> {
    HashMap::new()
}
