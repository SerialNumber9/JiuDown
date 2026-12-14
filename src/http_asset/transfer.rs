use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

use reqwest::{
    StatusCode,
    blocking::{Client, Response},
    header::{ACCEPT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, IF_RANGE, RANGE},
};

use crate::{
    audio_format::{self, AudioKind, AudioSource},
    core::{Event, TaskPatch, empty_patch},
    matroska,
    model::{Config, Link},
    resource_format::{self, Signature},
};

use super::{
    client, filename, is_attachment, response_filename,
    resume::{Partial, Validator},
    sanitize_name, with_referer,
};

struct Reply {
    response: Response,
    file: File,
    name: String,
    offset: u64,
    expected: Option<u64>,
    total: Option<u64>,
}

struct Progress<'a> {
    tx: &'a Sender<Event>,
    id: &'a str,
    rate: u64,
    received: u64,
    started: Instant,
    last_update: Instant,
}

impl Progress<'_> {
    fn report(&mut self, saved: u64, total: Option<u64>) {
        let _ = self.tx.send(Event::Progress(
            self.id.to_owned(),
            TaskPatch {
                progress: total
                    .filter(|size| *size > 0)
                    .map(|size| (saved as f32 / size as f32).clamp(0.0, 1.0)),
                speed: Some(format!(
                    "{:.1} KiB/s",
                    self.received as f64 / 1024.0 / self.started.elapsed().as_secs_f64().max(0.001)
                )),
                size: Some(format!("{:.2} MiB", saved as f64 / 1_048_576.0)),
                ..empty_patch()
            },
        ));
        self.last_update = Instant::now();
    }

    fn wrote(&mut self, chunk: u64, saved: u64, total: Option<u64>) {
        self.received += chunk;
        if self.rate > 0 {
            let expected =
                Duration::from_secs_f64(self.received as f64 / (self.rate as f64 * 1024.0));
            let delay = expected.saturating_sub(self.started.elapsed());
            if !delay.is_zero() {
                thread::sleep(delay);
            }
        }
        if self.last_update.elapsed() >= Duration::from_millis(250) {
            self.report(saved, total);
        }
    }
}

pub(super) fn download_to(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    base: &Path,
) -> Result<PathBuf, String> {
    download_into(
        id,
        link,
        config,
        tx,
        &base.join("网页资源"),
        Destination::Asset,
    )
}

pub(super) enum Destination {
    Asset,
    Mp4,
    Matroska(matroska::Source),
    Audio {
        source: AudioSource,
        verify_channels: bool,
    },
}

pub(super) fn download_into(
    id: &str,
    link: &Link,
    config: &Config,
    tx: &Sender<Event>,
    folder: &Path,
    destination: Destination,
) -> Result<PathBuf, String> {
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let partial = Partial::open(folder, link)?;
    let http = client(config, Duration::from_secs(120))?;
    let start = Instant::now();
    let mut progress = Progress {
        tx,
        id,
        rate: config.speed_limit,
        received: 0,
        started: start,
        last_update: start,
    };
    let mut buffer = [0u8; 64 * 1024];
    let chunk = if config.speed_limit > 0 {
        (config.speed_limit as usize)
            .saturating_mul(256)
            .clamp(256, buffer.len())
    } else {
        buffer.len()
    };

    for _ in 0..64 {
        let mut reply = choose_reply(&http, link, &partial)?;
        if reply.offset > 0 {
            progress.report(reply.offset, reply.total);
        }
        let saved = write_reply(&mut reply, &mut buffer[..chunk], &mut progress)?;
        if reply.total.is_some_and(|total| saved < total) {
            continue;
        }
        reply.file.sync_all().map_err(|error| error.to_string())?;
        drop(reply.file);
        let mut target = folder.join(format!("{id}-{}", reply.name));
        match destination {
            Destination::Asset => {
                if let Some(kind) = link.detected_file {
                    let mut prefix = Vec::new();
                    File::open(&partial.bytes)
                        .and_then(|file| {
                            file.take(audio_format::HEADER_BYTES as u64)
                                .read_to_end(&mut prefix)
                        })
                        .map_err(|error| error.to_string())?;
                    if resource_format::signature(&prefix) != Some(Signature::File(kind)) {
                        partial.discard();
                        return Err("下载内容的文件类型已变化，请重新获取".to_owned());
                    }
                    if let Some(name) = target.file_name().and_then(|name| name.to_str()) {
                        target.set_file_name(kind.filename(name));
                    }
                }
            }
            Destination::Mp4 => {
                if let Err(error) = check_mp4(&partial.bytes) {
                    partial.discard();
                    return Err(error);
                }
                target.set_extension("mp4");
            }
            Destination::Matroska(source) => {
                let mut file = File::open(&partial.bytes).map_err(|error| error.to_string())?;
                let bytes =
                    audio_format::file_prefix(&mut file).map_err(|error| error.to_string())?;
                drop(file);
                if matroska::inspect(&bytes).is_none_or(|metadata| metadata.source != source) {
                    partial.discard();
                    return Err("下载内容的容器或视频轨道已变化，请重新获取".to_owned());
                }
                target.set_extension(source.container.extension());
            }
            Destination::Audio {
                source,
                verify_channels,
            } => {
                if let Err(error) = check_audio(&partial.bytes, source, verify_channels) {
                    partial.discard();
                    return Err(error);
                }
                target.set_extension(source.kind.extension());
            }
        }
        partial.publish(&target)?;
        progress.report(saved, reply.total);
        return Ok(target);
    }
    Err("服务器返回了过多的短范围，已保留进度，可继续重试".to_owned())
}

fn check_audio(path: &Path, source: AudioSource, verify_channels: bool) -> Result<(), String> {
    let changed = || "下载内容的音频格式或声道已变化，请重新解析".to_owned();
    if source.kind == AudioKind::M4a {
        return check_mp4(path).map_err(|_| changed());
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let bytes = audio_format::file_prefix(&mut file).map_err(|error| error.to_string())?;
    if !source.kind.matches(&bytes)
        || verify_channels && audio_format::inspect(&bytes) != Some(source)
    {
        return Err(changed());
    }
    Ok(())
}

fn check_mp4(path: &Path) -> Result<(), String> {
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut offset = 0u64;
    while offset < 64 * 1024 {
        let mut header = [0; 8];
        if file.read_exact(&mut header).is_err() {
            break;
        }
        let mut atom_size = u64::from(u32::from_be_bytes(
            header[..4].try_into().expect("four bytes"),
        ));
        let header_size = if atom_size == 1 {
            let mut size = [0; 8];
            if file.read_exact(&mut size).is_err() {
                break;
            }
            atom_size = u64::from_be_bytes(size);
            16
        } else {
            8
        };
        if &header[4..] == b"ftyp" && atom_size >= header_size + 8 {
            let mut brand = [0; 4];
            if file.read_exact(&mut brand).is_ok() && &brand != b"qt  " {
                return Ok(());
            }
            break;
        }
        if atom_size < header_size || &header[4..] == b"mdat" {
            break;
        }
        let Some(next) = offset.checked_add(atom_size) else {
            break;
        };
        offset = next;
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| error.to_string())?;
    }
    Err("下载内容不再是已解析的 MP4，请重新解析".to_owned())
}

fn choose_reply(http: &Client, link: &Link, partial: &Partial) -> Result<Reply, String> {
    let request = || with_referer(http.get(&link.url), link).header(ACCEPT_ENCODING, "identity");
    let mut response = None;
    if let Some((validator, offset)) = partial.current() {
        let attempt = request()
            .header(RANGE, format!("bytes={offset}-"))
            .header(IF_RANGE, &validator.etag)
            .send()
            .map_err(request_error)?;
        if attempt.status() == StatusCode::PARTIAL_CONTENT {
            if let Some(length) = validator.confirmed_length(&attempt, offset) {
                check_type(&attempt)?;
                return Ok(Reply {
                    response: attempt,
                    file: partial.append_at(offset)?,
                    name: sanitize_name(&validator.name),
                    offset,
                    expected: Some(length),
                    total: Some(validator.total),
                });
            }
        } else if attempt.status() != StatusCode::RANGE_NOT_SATISFIABLE {
            response = Some(attempt);
        }
    }
    let response = match response {
        Some(response) => response,
        None => request().send().map_err(request_error)?,
    };
    let response = response.error_for_status().map_err(request_error)?;
    if !response.status().is_success()
        || response.status() == StatusCode::PARTIAL_CONTENT
        || response.headers().contains_key(CONTENT_RANGE)
    {
        return Err("服务器未返回完整文件".to_owned());
    }
    check_type(&response)?;
    let name =
        response_filename(response.headers()).unwrap_or_else(|| filename(response.url().as_str()));
    let total = response.content_length();
    let validator = (response.status() == StatusCode::OK)
        .then(|| Validator::from_response(&response, name.clone()))
        .flatten();
    let file = partial.reset(validator.as_ref())?;
    Ok(Reply {
        response,
        file,
        name,
        offset: 0,
        expected: total,
        total,
    })
}

fn check_type(response: &Response) -> Result<(), String> {
    let html = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/html"));
    if html && !is_attachment(response.headers()) {
        return Err("资源返回的是网页而不是文件，请重新抓取".to_owned());
    }
    Ok(())
}

fn request_error(error: reqwest::Error) -> String {
    format!("无法获取网页资源：{}", error.without_url())
}

fn write_reply(
    reply: &mut Reply,
    buffer: &mut [u8],
    progress: &mut Progress<'_>,
) -> Result<u64, String> {
    let mut written = 0u64;
    loop {
        let read = reply
            .response
            .read(buffer)
            .map_err(|_| "读取文件时连接中断，可重试".to_owned())?;
        if read == 0 {
            break;
        }
        written = written
            .checked_add(read as u64)
            .ok_or_else(|| "传输文件长度无效".to_owned())?;
        if reply.expected.is_some_and(|expected| written > expected) {
            return Err("服务器返回的文件超出声明长度".to_owned());
        }
        reply
            .file
            .write_all(&buffer[..read])
            .map_err(|error| error.to_string())?;
        progress.wrote(read as u64, reply.offset + written, reply.total);
    }
    if reply.expected.is_some_and(|expected| expected != written) {
        return Err("网页资源下载不完整，可重试".to_owned());
    }
    Ok(reply.offset + written)
}
