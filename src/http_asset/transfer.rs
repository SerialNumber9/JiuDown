use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::Sender,
    },
    thread,
    time::{Duration, Instant},
};

use reqwest::{
    StatusCode,
    blocking::{Client, Response},
    header::{
        ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, IF_RANGE,
        RANGE,
    },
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

const PARALLEL_MIN_SIZE: u64 = 4 * 1024 * 1024;
const PARALLEL_LARGE_SIZE: u64 = 32 * 1024 * 1024;
const WORKER_BUFFER_BYTES: usize = 128 * 1024;
const MIN_STEAL_BYTES: u64 = 256 * 1024;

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

    if config.speed_limit == 0 && !partial.bytes.exists() && partial.current().is_none() {
        if let Some((name, total)) = try_parallel_range_download(id, link, &http, &partial, tx) {
            let target = finalize_partial(id, link, &partial, folder, &name, destination)?;
            progress.received = total;
            progress.report(total, Some(total));
            return Ok(target);
        }
    }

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
        let target = finalize_partial(id, link, &partial, folder, &reply.name, destination)?;
        progress.report(saved, reply.total);
        return Ok(target);
    }
    Err("服务器返回了过多的短范围，已保留进度，可继续重试".to_owned())
}

fn finalize_partial(
    id: &str,
    link: &Link,
    partial: &Partial,
    folder: &Path,
    name: &str,
    destination: Destination,
) -> Result<PathBuf, String> {
    let mut target = folder.join(format!("{id}-{name}"));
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
    Ok(target)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RangeSlot {
    cursor: u64,
    end: u64,
    active: bool,
}

impl RangeSlot {
    fn remaining(&self) -> u64 {
        (self.end + 1).saturating_sub(self.cursor)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClaimedRange {
    slot_id: usize,
    start: u64,
    end: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WriteSlice {
    offset: u64,
    len: usize,
    done: bool,
}

struct RangeScheduler {
    slots: Vec<RangeSlot>,
    min_steal_bytes: u64,
}

impl RangeScheduler {
    fn new(total: u64, workers: u64, min_steal_bytes: u64) -> Self {
        let workers = workers.max(1).min(total.max(1));
        let chunk_size = total / workers;
        let slots = (0..workers)
            .map(|i| {
                let start = i * chunk_size;
                let end = if i + 1 == workers {
                    total - 1
                } else {
                    (i + 1) * chunk_size - 1
                };
                RangeSlot {
                    cursor: start,
                    end,
                    active: false,
                }
            })
            .collect();
        Self {
            slots,
            min_steal_bytes: min_steal_bytes.max(1),
        }
    }

    fn acquire(&mut self) -> Option<ClaimedRange> {
        if let Some((slot_id, slot)) = self
            .slots
            .iter_mut()
            .enumerate()
            .find(|(_, slot)| !slot.active && slot.remaining() > 0)
        {
            slot.active = true;
            return Some(ClaimedRange {
                slot_id,
                start: slot.cursor,
                end: slot.end,
            });
        }

        let min_splittable = self.min_steal_bytes.saturating_mul(2);
        let (victim_id, remaining) = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.active)
            .map(|(idx, slot)| (idx, slot.remaining()))
            .filter(|&(_, rem)| rem >= min_splittable)
            .max_by_key(|&(_, rem)| rem)?;

        let victim = &mut self.slots[victim_id];
        let mid = victim.cursor + remaining / 2;
        let stolen_end = victim.end;
        victim.end = mid - 1;

        let new_id = self.slots.len();
        self.slots.push(RangeSlot {
            cursor: mid,
            end: stolen_end,
            active: true,
        });
        Some(ClaimedRange {
            slot_id: new_id,
            start: mid,
            end: stolen_end,
        })
    }

    fn advance(&mut self, slot_id: usize, read: usize) -> WriteSlice {
        let slot = &mut self.slots[slot_id];
        let remaining = slot.remaining();
        let len = (read as u64).min(remaining) as usize;
        let offset = slot.cursor;
        slot.cursor += len as u64;
        let done = slot.remaining() == 0;
        if done {
            slot.active = false;
        }
        WriteSlice { offset, len, done }
    }

    fn is_done(&self, slot_id: usize) -> bool {
        self.slots[slot_id].remaining() == 0
    }
}

#[cfg(windows)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let written = file.seek_write(buf, offset)?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            ));
        }
        buf = &buf[written..];
        offset = offset
            .checked_add(written as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "offset overflow"))?;
    }
    Ok(())
}

#[cfg(unix)]
fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    while !buf.is_empty() {
        let written = file.write_at(buf, offset)?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            ));
        }
        buf = &buf[written..];
        offset = offset
            .checked_add(written as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "offset overflow"))?;
    }
    Ok(())
}

fn try_parallel_range_download(
    id: &str,
    link: &Link,
    http: &Client,
    partial: &Partial,
    tx: &Sender<Event>,
) -> Option<(String, u64)> {
    parallel_range_download_with_threshold(id, link, http, partial, tx, PARALLEL_MIN_SIZE)
}

fn parallel_range_download_with_threshold(
    id: &str,
    link: &Link,
    http: &Client,
    partial: &Partial,
    tx: &Sender<Event>,
    min_size: u64,
) -> Option<(String, u64)> {
    parallel_range_download_with_options(
        id,
        link,
        http,
        partial,
        tx,
        min_size,
        MIN_STEAL_BYTES,
    )
}

fn parallel_range_download_with_options(
    id: &str,
    link: &Link,
    http: &Client,
    partial: &Partial,
    tx: &Sender<Event>,
    min_size: u64,
    min_steal_bytes: u64,
) -> Option<(String, u64)> {
    let head = with_referer(http.head(&link.url), link)
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .ok()?;
    if head.status() != StatusCode::OK || check_type(&head).is_err() {
        return None;
    }
    let accepts_bytes = head
        .headers()
        .get(ACCEPT_RANGES)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|part| part.trim().eq_ignore_ascii_case("bytes"))
        });
    if !accepts_bytes {
        return None;
    }
    let total = head
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())?;
    if total < min_size {
        return None;
    }
    let expected_etag = strong_etag(head.headers())?;
    let name =
        response_filename(head.headers()).unwrap_or_else(|| filename(head.url().as_str()));

    let file = partial.reset(None).ok()?;
    if file.set_len(total).is_err() {
        drop(file);
        partial.discard();
        return None;
    }

    let workers: u64 = if total >= PARALLEL_LARGE_SIZE { 8 } else { 4 };
    let scheduler = Mutex::new(RangeScheduler::new(total, workers, min_steal_bytes));
    let downloaded = AtomicU64::new(0);
    let failed = AtomicBool::new(false);
    let started = Instant::now();
    let last_update = Mutex::new(started);

    thread::scope(|scope| {
        for _ in 0..workers {
            let file = &file;
            let scheduler = &scheduler;
            let downloaded = &downloaded;
            let failed = &failed;
            let last_update = &last_update;
            let expected_etag = expected_etag.as_str();
            scope.spawn(move || {
                let mut buffer = vec![0u8; WORKER_BUFFER_BYTES];
                loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let claimed = {
                        let Ok(mut sched) = scheduler.lock() else {
                            failed.store(true, Ordering::Relaxed);
                            break;
                        };
                        sched.acquire()
                    };
                    let Some(claimed) = claimed else {
                        break;
                    };
                    let res = download_claimed_range(
                        http,
                        link,
                        file,
                        &mut buffer,
                        claimed,
                        scheduler,
                        total,
                        &expected_etag,
                        id,
                        tx,
                        downloaded,
                        failed,
                        started,
                        last_update,
                    );
                    if res.is_err() {
                        failed.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            });
        }
    });

    if failed.load(Ordering::Relaxed) || downloaded.load(Ordering::Relaxed) != total {
        drop(file);
        partial.discard();
        return None;
    }

    if file.sync_all().is_err() {
        drop(file);
        partial.discard();
        return None;
    }

    Some((name, total))
}

fn strong_etag(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let raw = headers.get(reqwest::header::ETAG)?.to_str().ok()?.trim();
    if raw.len() < 2 || raw.starts_with("W/") || raw.starts_with("w/") {
        return None;
    }
    if raw.starts_with('"') && raw.ends_with('"') {
        Some(raw.to_owned())
    } else {
        None
    }
}

fn verify_content_range(
    headers: &reqwest::header::HeaderMap,
    expected_start: u64,
    expected_end: u64,
    expected_total: u64,
) -> bool {
    let Some(raw) = headers
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(rest) = raw.trim().strip_prefix("bytes ") else {
        return false;
    };
    let Some((range_part, total_part)) = rest.split_once('/') else {
        return false;
    };
    let Some((start_s, end_s)) = range_part.split_once('-') else {
        return false;
    };
    let Ok(start) = start_s.trim().parse::<u64>() else {
        return false;
    };
    let Ok(end) = end_s.trim().parse::<u64>() else {
        return false;
    };
    let Ok(total) = total_part.trim().parse::<u64>() else {
        return false;
    };
    start == expected_start && end == expected_end && total == expected_total
}

#[allow(clippy::too_many_arguments)]
fn download_claimed_range(
    http: &Client,
    link: &Link,
    file: &File,
    buffer: &mut [u8],
    claimed: ClaimedRange,
    scheduler: &Mutex<RangeScheduler>,
    total: u64,
    expected_etag: &str,
    id: &str,
    tx: &Sender<Event>,
    downloaded: &AtomicU64,
    failed: &AtomicBool,
    started: Instant,
    last_update: &Mutex<Instant>,
) -> Result<(), ()> {
    let expected = claimed.end - claimed.start + 1;
    let mut response = with_referer(http.get(&link.url), link)
        .header(ACCEPT_ENCODING, "identity")
        .header(reqwest::header::IF_RANGE, expected_etag)
        .header(RANGE, format!("bytes={}-{}", claimed.start, claimed.end))
        .send()
        .map_err(|_| ())?;
    if response.status() != StatusCode::PARTIAL_CONTENT {
        return Err(());
    }
    if strong_etag(response.headers()).as_deref() != Some(expected_etag) {
        return Err(());
    }
    if !verify_content_range(response.headers(), claimed.start, claimed.end, total) {
        return Err(());
    }
    if response
        .content_length()
        .is_some_and(|length| length != expected)
    {
        return Err(());
    }

    loop {
        if failed.load(Ordering::Relaxed) {
            return Err(());
        }
        let read = response.read(buffer).map_err(|_| ())?;
        if read == 0 {
            let done = scheduler
                .lock()
                .map_err(|_| ())?
                .is_done(claimed.slot_id);
            return if done { Ok(()) } else { Err(()) };
        }
        let slice = scheduler
            .lock()
            .map_err(|_| ())?
            .advance(claimed.slot_id, read);
        if slice.len > 0 {
            write_all_at(file, &buffer[..slice.len], slice.offset).map_err(|_| ())?;

            let saved = downloaded.fetch_add(slice.len as u64, Ordering::Relaxed) + slice.len as u64;
            if let Ok(mut last) = last_update.try_lock() {
                if last.elapsed() >= Duration::from_millis(250) {
                    let _ = tx.send(Event::Progress(
                        id.to_owned(),
                        TaskPatch {
                            progress: Some((saved as f32 / total as f32).clamp(0.0, 1.0)),
                            speed: Some(format!(
                                "{:.1} KiB/s",
                                saved as f64 / 1024.0 / started.elapsed().as_secs_f64().max(0.001)
                            )),
                            size: Some(format!("{:.2} MiB", saved as f64 / 1_048_576.0)),
                            ..empty_patch()
                        },
                    ));
                    *last = Instant::now();
                }
            }
        }
        if slice.done {
            return Ok(());
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{Arc, mpsc},
    };

    #[test]
    fn parallel_range_download_produces_byte_identical_file() {
        let payload: Vec<u8> = (0..(256 * 1024 + 17))
            .map(|i| ((i * 31 + 7) % 251) as u8)
            .collect();
        let data = Arc::new(payload.clone());
        let range_requests = Arc::new(AtomicU64::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
        let addr = listener.local_addr().expect("local addr");

        let server_data = Arc::clone(&data);
        let server_ranges = Arc::clone(&range_requests);
        let server = thread::spawn(move || {
            // Expect 1 HEAD + 4 parallel GET Range requests
            let mut handlers = Vec::new();
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().expect("accept connection");
                let data = Arc::clone(&server_data);
                let range_counter = Arc::clone(&server_ranges);
                handlers.push(thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                    let mut request_line = String::new();
                    reader.read_line(&mut request_line).expect("read req line");
                    let mut range_header = None;
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).expect("read header");
                        if line == "\r\n" || line.is_empty() {
                            break;
                        }
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("range") {
                                range_header = Some(v.trim().to_owned());
                            }
                        }
                    }

                    if request_line.starts_with("HEAD ") {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        stream.write_all(header.as_bytes()).expect("write head");
                    } else if let Some(range) = range_header.and_then(|r| r.strip_prefix("bytes=").map(str::to_owned)) {
                        let (s, e) = range.split_once('-').expect("range bounds");
                        let start: usize = s.parse().expect("start");
                        let end: usize = e.parse().expect("end");
                        let slice = &data[start..=end];
                        range_counter.fetch_add(1, Ordering::Relaxed);
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                            data.len(),
                            slice.len()
                        );
                        stream.write_all(header.as_bytes()).expect("write 206 head");
                        stream.write_all(slice).expect("write 206 body");
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len()
                        );
                        stream.write_all(header.as_bytes()).expect("write 200 head");
                        stream.write_all(&data).expect("write 200 body");
                    }
                    let _ = stream.flush();
                }));
            }
            for h in handlers {
                h.join().expect("join server handler");
            }
        });

        let dir = tempfile::TempDir::new().expect("temp dir");
        let link = Link::new(format!("http://{addr}/sample.bin"), 0);
        let config = Config::default();
        let http = client(&config, Duration::from_secs(10)).expect("http client");
        let partial = Partial::open(dir.path(), &link).expect("open partial");
        let (tx, _rx) = mpsc::channel();

        let result = parallel_range_download_with_threshold(
            "t1",
            &link,
            &http,
            &partial,
            &tx,
            64 * 1024,
        );
        let (name, total) = result.expect("parallel download should succeed");
        assert_eq!(name, "sample.bin");
        assert_eq!(total, payload.len() as u64);
        assert_eq!(range_requests.load(Ordering::Relaxed), 4);

        let target = finalize_partial("t1", &link, &partial, dir.path(), &name, Destination::Asset)
            .expect("finalize partial");
        let downloaded = fs::read(&target).expect("read output");
        assert_eq!(downloaded, payload);

        server.join().expect("join server");
        drop(dir);
    }

    #[test]
    fn range_scheduler_splits_largest_remaining_and_clamps_victim() {
        let mut sched = RangeScheduler::new(1000, 2, 100);
        let first = sched.acquire().expect("first slot");
        let second = sched.acquire().expect("second slot");
        assert_eq!((first.start, first.end), (0, 499));
        assert_eq!((second.start, second.end), (500, 999));

        // Worker 0 makes fast progress and finishes its entire range.
        let s0 = sched.advance(first.slot_id, 500);
        assert_eq!(
            s0,
            WriteSlice {
                offset: 0,
                len: 500,
                done: true
            }
        );

        // Worker 1 has only written 100 bytes (400 remaining >= 2 * 100).
        let s1 = sched.advance(second.slot_id, 100);
        assert_eq!(
            s1,
            WriteSlice {
                offset: 500,
                len: 100,
                done: false
            }
        );

        // Worker 0 steals the second half of Worker 1's remaining range (600..=999 -> steals 800..=999).
        let stolen = sched.acquire().expect("stolen slot");
        assert_eq!((stolen.start, stolen.end), (800, 999));

        // Worker 1 receives a large read (300 bytes), which must be clamped to 200 bytes (600..=799).
        let clamped = sched.advance(second.slot_id, 300);
        assert_eq!(
            clamped,
            WriteSlice {
                offset: 600,
                len: 200,
                done: true
            }
        );

        // Stolen slot has 200 bytes remaining (== 2 * 100), so it can be split once more into 800..=899 and 900..=999.
        let stolen2 = sched.acquire().expect("second steal");
        assert_eq!((stolen2.start, stolen2.end), (900, 999));

        // Now each active slot has only 100 bytes left (< 2 * 100), so no further stealing occurs.
        assert_eq!(sched.acquire(), None);

        assert_eq!(
            sched.advance(stolen.slot_id, 100),
            WriteSlice {
                offset: 800,
                len: 100,
                done: true
            }
        );
        assert_eq!(
            sched.advance(stolen2.slot_id, 100),
            WriteSlice {
                offset: 900,
                len: 100,
                done: true
            }
        );
        assert_eq!(sched.acquire(), None);
    }

    #[test]
    fn write_all_at_concurrent_positional_writes_are_byte_identical() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("positional.bin");
        let payload: Vec<u8> = (0..(128 * 1024 + 33))
            .map(|i| ((i * 17 + 3) % 251) as u8)
            .collect();
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)
            .expect("create file");
        file.set_len(payload.len() as u64).expect("set_len");

        let chunk = payload.len() / 4;
        thread::scope(|scope| {
            for i in 0..4 {
                let start = i * chunk;
                let end = if i == 3 { payload.len() } else { (i + 1) * chunk };
                let slice = &payload[start..end];
                let file = &file;
                scope.spawn(move || {
                    write_all_at(file, slice, start as u64).expect("positional write");
                });
            }
        });
        file.sync_all().expect("sync_all");
        drop(file);

        assert_eq!(fs::read(&path).expect("read back"), payload);
    }

    #[test]
    fn work_stealing_download_splits_slow_straggler_and_matches_payload() {
        let payload: Vec<u8> = (0..(256 * 1024 + 29))
            .map(|i| ((i * 29 + 11) % 251) as u8)
            .collect();
        let data = Arc::new(payload.clone());
        let range_requests = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local listener");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let addr = listener.local_addr().expect("local addr");

        let server_data = Arc::clone(&data);
        let server_ranges = Arc::clone(&range_requests);
        let server_stop = Arc::clone(&stop);
        let server = thread::spawn(move || {
            let mut handlers = Vec::new();
            while !server_stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let data = Arc::clone(&server_data);
                        let range_counter = Arc::clone(&server_ranges);
                        handlers.push(thread::spawn(move || {
                            let mut reader =
                                BufReader::new(stream.try_clone().expect("clone stream"));
                            let mut request_line = String::new();
                            if reader.read_line(&mut request_line).is_err() {
                                return;
                            }
                            let mut range_header = None;
                            loop {
                                let mut line = String::new();
                                if reader.read_line(&mut line).is_err()
                                    || line == "\r\n"
                                    || line.is_empty()
                                {
                                    break;
                                }
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("range") {
                                        range_header = Some(v.trim().to_owned());
                                    }
                                }
                            }

                            if request_line.starts_with("HEAD ") {
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                                    data.len()
                                );
                                let _ = stream.write_all(header.as_bytes());
                            } else if let Some(range) = range_header
                                .and_then(|r| r.strip_prefix("bytes=").map(str::to_owned))
                            {
                                let (s, e) = range.split_once('-').expect("range bounds");
                                let start: usize = s.parse().expect("start");
                                let end: usize = e.parse().expect("end");
                                let slice = &data[start..=end];
                                range_counter.fetch_add(1, Ordering::Relaxed);
                                let header = format!(
                                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                                    data.len(),
                                    slice.len()
                                );
                                if stream.write_all(header.as_bytes()).is_err() {
                                    return;
                                }
                                // Artificially slow down the first initial range so idle workers steal its tail.
                                if start == 0 {
                                    for part in slice.chunks(4096) {
                                        if stream.write_all(part).is_err() {
                                            break;
                                        }
                                        let _ = stream.flush();
                                        thread::sleep(Duration::from_millis(12));
                                    }
                                } else {
                                    let _ = stream.write_all(slice);
                                }
                            }
                            let _ = stream.flush();
                        }));
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
            for h in handlers {
                let _ = h.join();
            }
        });

        let dir = tempfile::TempDir::new().expect("temp dir");
        let link = Link::new(format!("http://{addr}/steal.bin"), 0);
        let config = Config::default();
        let http = client(&config, Duration::from_secs(10)).expect("http client");
        let partial = Partial::open(dir.path(), &link).expect("open partial");
        let (tx, _rx) = mpsc::channel();

        let result = parallel_range_download_with_options(
            "t2",
            &link,
            &http,
            &partial,
            &tx,
            64 * 1024,
            8 * 1024,
        );
        stop.store(true, Ordering::Relaxed);
        server.join().expect("join server");

        let (name, total) = result.expect("work-stealing download should succeed");
        assert_eq!(name, "steal.bin");
        assert_eq!(total, payload.len() as u64);
        assert!(
            range_requests.load(Ordering::Relaxed) > 4,
            "expected idle workers to steal ranges from the slow straggler"
        );

        let target = finalize_partial("t2", &link, &partial, dir.path(), &name, Destination::Asset)
            .expect("finalize partial");
        let downloaded = fs::read(&target).expect("read output");
        assert_eq!(downloaded, payload);
        drop(dir);
    }

    #[test]
    fn strong_etag_and_content_range_validation_rejects_mismatches() {
        let mut h = reqwest::header::HeaderMap::new();
        assert_eq!(strong_etag(&h), None);
        h.insert(reqwest::header::ETAG, "W/\"abc\"".parse().unwrap());
        assert_eq!(strong_etag(&h), None);
        h.insert(reqwest::header::ETAG, "\"abc123\"".parse().unwrap());
        assert_eq!(strong_etag(&h).as_deref(), Some("\"abc123\""));

        assert!(!verify_content_range(&h, 0, 99, 1000));
        h.insert(
            reqwest::header::CONTENT_RANGE,
            "bytes 0-99/1000".parse().unwrap(),
        );
        assert!(verify_content_range(&h, 0, 99, 1000));
        assert!(!verify_content_range(&h, 1, 99, 1000));
        assert!(!verify_content_range(&h, 0, 98, 1000));
        assert!(!verify_content_range(&h, 0, 99, 999));
    }
}
