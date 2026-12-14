use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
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
    let name =
        response_filename(head.headers()).unwrap_or_else(|| filename(head.url().as_str()));

    let prealloc = partial.reset(None).ok()?;
    if prealloc.set_len(total).is_err() {
        drop(prealloc);
        partial.discard();
        return None;
    }
    drop(prealloc);

    let chunks: u64 = if total >= PARALLEL_LARGE_SIZE { 8 } else { 4 };
    let chunk_size = total / chunks;
    let ranges: Vec<(u64, u64)> = (0..chunks)
        .map(|i| {
            let start = i * chunk_size;
            let end = if i + 1 == chunks {
                total - 1
            } else {
                (i + 1) * chunk_size - 1
            };
            (start, end)
        })
        .collect();

    let downloaded = AtomicU64::new(0);
    let failed = AtomicBool::new(false);
    let started = Instant::now();
    let last_update = Mutex::new(started);

    thread::scope(|scope| {
        for (start, end) in ranges {
            let downloaded = &downloaded;
            let failed = &failed;
            let last_update = &last_update;
            scope.spawn(move || {
                let res = download_range_chunk(
                    http,
                    link,
                    &partial.bytes,
                    start,
                    end,
                    total,
                    id,
                    tx,
                    downloaded,
                    failed,
                    started,
                    last_update,
                );
                if res.is_err() {
                    failed.store(true, Ordering::Relaxed);
                }
            });
        }
    });

    if failed.load(Ordering::Relaxed) || downloaded.load(Ordering::Relaxed) != total {
        partial.discard();
        return None;
    }

    if let Ok(file) = OpenOptions::new().write(true).open(&partial.bytes) {
        if file.sync_all().is_err() {
            drop(file);
            partial.discard();
            return None;
        }
    } else {
        partial.discard();
        return None;
    }

    Some((name, total))
}

#[allow(clippy::too_many_arguments)]
fn download_range_chunk(
    http: &Client,
    link: &Link,
    path: &Path,
    start: u64,
    end: u64,
    total: u64,
    id: &str,
    tx: &Sender<Event>,
    downloaded: &AtomicU64,
    failed: &AtomicBool,
    started: Instant,
    last_update: &Mutex<Instant>,
) -> Result<(), ()> {
    let expected = end - start + 1;
    let mut response = with_referer(http.get(&link.url), link)
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, format!("bytes={start}-{end}"))
        .send()
        .map_err(|_| ())?;
    if response.status() != StatusCode::PARTIAL_CONTENT {
        return Err(());
    }
    if response
        .content_length()
        .is_some_and(|length| length != expected)
    {
        return Err(());
    }

    let mut file = OpenOptions::new().write(true).open(path).map_err(|_| ())?;
    file.seek(SeekFrom::Start(start)).map_err(|_| ())?;

    let mut buffer = [0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        if failed.load(Ordering::Relaxed) {
            return Err(());
        }
        let read = response.read(&mut buffer).map_err(|_| ())?;
        if read == 0 {
            break;
        }
        written = written.checked_add(read as u64).ok_or(())?;
        if written > expected {
            return Err(());
        }
        file.write_all(&buffer[..read]).map_err(|_| ())?;

        let saved = downloaded.fetch_add(read as u64, Ordering::Relaxed) + read as u64;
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

    if written != expected {
        return Err(());
    }
    Ok(())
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
                            "HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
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
                            "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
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
}
