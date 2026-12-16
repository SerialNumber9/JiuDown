mod encryption;
mod packed;
mod pipeline;
mod range;

use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    ops::RangeInclusive,
    path::Path,
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

use reqwest::blocking::Client;
use url::Url;

use super::{Event, TaskPatch, empty_patch};
use crate::model::Link;

pub(super) use encryption::{Cipher, Key, Protection};
pub(super) use packed::PackedAudio;
pub(super) use range::{RangeSource, open_part};

const MAX_MERGED_RANGE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Part {
    pub url: Url,
    pub range: Option<RangeInclusive<u64>>,
}

pub(super) struct Track {
    pub initialization: Option<Part>,
    pub segments: Vec<Part>,
    pub source: Option<RangeSource>,
    pub protection: Option<Box<Protection>>,
}

impl Track {
    pub fn extension(&self) -> &'static str {
        if self.initialization.is_some() {
            "m4s"
        } else {
            "ts"
        }
    }

    pub fn part_count(&self) -> usize {
        self.segments.len() + usize::from(self.initialization.is_some())
    }
}

#[derive(Debug)]
pub(super) enum Failure {
    Transfer(String),
    Unsupported(String),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Transfer(error.to_string())
    }
}

pub(super) fn resource_url(base: &Url, address: &str) -> Result<Url, String> {
    let url = base
        .join(address)
        .map_err(|_| "无效的分片地址".to_owned())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.as_str().len() > 16_384
    {
        return Err("分片地址必须是有效的 HTTP 或 HTTPS 地址".to_owned());
    }
    Ok(url)
}

pub(super) struct Transfer<'a> {
    http: &'a Client,
    link: &'a Link,
    protocol: &'static str,
    limit: u64,
    events: &'a Sender<Event>,
    id: &'a str,
    started: Instant,
    last_report: Instant,
    bytes: u64,
    completed: usize,
    total: usize,
    container: Container,
}

#[derive(Default)]
enum Container {
    #[default]
    Unknown,
    MpegTs,
    Packed(PackedAudio),
}

impl<'a> Transfer<'a> {
    pub fn new(
        http: &'a Client,
        link: &'a Link,
        protocol: &'static str,
        limit: u64,
        events: &'a Sender<Event>,
        id: &'a str,
        total: usize,
    ) -> Self {
        let started = Instant::now();
        Self {
            http,
            link,
            protocol,
            limit,
            events,
            id,
            started,
            last_report: started,
            bytes: 0,
            completed: 0,
            total,
            container: Container::Unknown,
        }
    }

    pub fn write_file(
        &mut self,
        path: &Path,
        track: &Track,
    ) -> Result<Option<PackedAudio>, Failure> {
        let mut output = BufWriter::new(File::create(path)?);
        self.write(&mut output, track)?;
        output.flush()?;
        Ok(match std::mem::take(&mut self.container) {
            Container::Packed(audio) => Some(audio),
            _ => None,
        })
    }

    fn write(&mut self, output: &mut impl Write, track: &Track) -> Result<(), Failure> {
        let mut buffer = [0; 64 * 1024];
        let chunk = if self.limit > 0 {
            self.limit
                .saturating_mul(256)
                .clamp(256, buffer.len() as u64) as usize
        } else {
            buffer.len()
        };
        let kind = if track.initialization.is_some() {
            PartKind::Mp4Segment
        } else {
            PartKind::TransportStream
        };
        let parts = track
            .initialization
            .iter()
            .map(|part| {
                (
                    part,
                    PartKind::Mp4Initialization,
                    track
                        .protection
                        .as_ref()
                        .and_then(|cipher| cipher.initialization.as_ref()),
                )
            })
            .chain(track.segments.iter().enumerate().map(|(index, part)| {
                let cipher = track
                    .protection
                    .as_ref()
                    .and_then(|cipher| cipher.segments[index].as_ref());
                (part, kind, cipher)
            }));
        let buffer = &mut buffer[..chunk];
        if let Some(source) = &track.source {
            self.write_indexed(output, track, source, buffer)?;
        } else if track.protection.is_none() && self.limit == 0 && track.part_count() >= 2 {
            let all_parts: Vec<(&Part, PartKind)> = parts.map(|(part, kind, _)| (part, kind)).collect();
            let http = self.http;
            const MAX_PIPELINE_SEGMENT_BYTES: u64 = 64 * 1024 * 1024;
            let link = self.link;
            let protocol = self.protocol;
            pipeline::run_pipeline(
                all_parts.len(),
                pipeline::PIPELINE_WORKERS,
                pipeline::MAX_IN_FLIGHT,
                |idx| {
                    let (part, _) = all_parts[idx];
                    let mut reply = open_part(http, link, part, None, 0)
                        .map_err(|error| Failure::Transfer(format!("{protocol} 分片 {} {error}", idx + 1)))?;
                    if reply.length.is_some_and(|len| len > MAX_PIPELINE_SEGMENT_BYTES) {
                        return Err(Failure::Transfer(format!(
                            "{protocol} 分片 {} 超过单分片大小上限（64 MiB）",
                            idx + 1
                        )));
                    }
                    let mut data = Vec::with_capacity(
                        reply.length.unwrap_or(0).min(16 * 1024 * 1024) as usize,
                    );
                    reply
                        .body
                        .take(MAX_PIPELINE_SEGMENT_BYTES + 1)
                        .read_to_end(&mut data)
                        .map_err(|err| {
                            Failure::Transfer(format!("{protocol} 分片 {} {err}", idx + 1))
                        })?;
                    if data.len() as u64 > MAX_PIPELINE_SEGMENT_BYTES {
                        return Err(Failure::Transfer(format!(
                            "{protocol} 分片 {} 超过单分片大小上限（64 MiB）",
                            idx + 1
                        )));
                    }
                    Ok::<_, Failure>(data)
                },
                |idx, data| {
                    let (_, kind) = all_parts[idx];
                    let len = data.len() as u64;
                    let mut cursor = std::io::Cursor::new(data);
                    self.copy(output, &mut cursor, kind, Some(len), buffer)?;
                    self.finish_part();
                    Ok(())
                },
            )?;
        } else {
            let mut encrypted = track
                .protection
                .as_ref()
                .map(|_| vec![0; 2 * (chunk.next_multiple_of(16) + 16)]);
            for (part, kind, cipher) in parts {
                let key = cipher
                    .map(|cipher| cipher.key.load(self.http, self.link))
                    .transpose()
                    .map_err(Failure::Transfer)?;
                let mut reply = open_part(self.http, self.link, part, None, self.limit)
                    .map_err(|error| self.invalid(&error))?;
                if let Some((key, cipher)) = key.zip(cipher) {
                    if reply
                        .length
                        .is_some_and(|length| length == 0 || !length.is_multiple_of(16))
                    {
                        return Err(self.invalid("AES-128 密文长度无效"));
                    }
                    let before = self.bytes;
                    let mut plaintext = encryption::Decrypt::new(
                        reply.body,
                        key,
                        &cipher.iv,
                        reply.length,
                        encrypted.as_mut().expect("encryption buffer"),
                    );
                    if let Err(error) = self.copy(output, &mut plaintext, kind, None, buffer) {
                        // A supported cipher can carry an unsupported media format.
                        // Verify its last block before allowing the normal demuxer fallback.
                        if matches!(error, Failure::Unsupported(_)) {
                            loop {
                                let bytes = plaintext.read(buffer)?;
                                if bytes == 0 {
                                    break;
                                }
                                self.received(bytes as u64);
                            }
                        }
                        return Err(error);
                    }
                    let padding = plaintext
                        .ciphertext_bytes()
                        .saturating_sub(self.bytes - before);
                    self.received(padding);
                } else {
                    self.copy(output, &mut reply.body, kind, reply.length, buffer)?;
                }
                self.finish_part();
            }
        }
        Ok(())
    }

    fn write_indexed(
        &mut self,
        output: &mut impl Write,
        track: &Track,
        source: &RangeSource,
        buffer: &mut [u8],
    ) -> Result<(), Failure> {
        if let Some(init) = &track.initialization {
            let mut reply = open_part(self.http, self.link, init, Some(source), self.limit)
                .map_err(|error| self.invalid(&error))?;
            self.copy(
                output,
                &mut reply.body,
                PartKind::Mp4Initialization,
                reply.length,
                buffer,
            )?;
            self.finish_part();
        }
        let mut parts = track.segments.as_slice();
        while let Some(first) = parts.first() {
            let start = *first.range.as_ref().expect("indexed part range").start();
            let mut end = *first.range.as_ref().expect("indexed part range").end();
            let mut count = 1;
            for next in &parts[1..] {
                let next = next.range.as_ref().expect("indexed part range");
                if end.checked_add(1) != Some(*next.start())
                    || next.end() - start >= MAX_MERGED_RANGE_BYTES
                {
                    break;
                }
                end = *next.end();
                count += 1;
            }
            let combined = Part {
                url: first.url.clone(),
                range: Some(start..=end),
            };
            let mut reply = open_part(self.http, self.link, &combined, Some(source), self.limit)
                .map_err(|error| self.invalid(&error))?;
            for part in &parts[..count] {
                let range = part.range.as_ref().expect("indexed part range");
                let length = range.end() - range.start() + 1;
                self.copy(
                    output,
                    &mut reply.body.by_ref().take(length),
                    PartKind::Mp4Segment,
                    Some(length),
                    buffer,
                )?;
                self.finish_part();
            }
            if reply.body.read(&mut [0; 1])? != 0 {
                return Err(self.invalid("合并范围超出声明长度"));
            }
            parts = &parts[count..];
        }
        Ok(())
    }

    fn finish_part(&mut self) {
        self.completed += 1;
        self.report();
    }

    fn copy(
        &mut self,
        output: &mut impl Write,
        response: &mut impl Read,
        kind: PartKind,
        expected: Option<u64>,
        buffer: &mut [u8],
    ) -> Result<(), Failure> {
        let mut prefix = [0; 188 * 2];
        let signature = match kind {
            PartKind::TransportStream => &mut prefix[..],
            _ => &mut prefix[..8],
        };
        if matches!(kind, PartKind::TransportStream) {
            response.read_exact(&mut signature[..3])?;
            if &signature[..3] == b"ID3" {
                let previous = match std::mem::take(&mut self.container) {
                    Container::Packed(track) => Some(track),
                    Container::Unknown => None,
                    Container::MpegTs => return Err(self.invalid("分片封装中途改变")),
                };
                let before = self.bytes;
                let track = packed::copy(response, output, previous, |bytes| self.received(bytes))?;
                if expected.is_some_and(|length| self.bytes - before != length) {
                    return Err(self.invalid("不完整"));
                }
                self.container = Container::Packed(track);
                return Ok(());
            }
            if matches!(self.container, Container::Packed(_)) {
                return Err(self.invalid("音频分片缺少 ID3 时间戳"));
            }
            self.container = Container::MpegTs;
            response.read_exact(&mut signature[3..])?;
        } else {
            response.read_exact(signature)?;
        }
        if !kind.matches(signature) {
            return Err(Failure::Unsupported(format!(
                "{} 分片容器与清单不符",
                self.protocol
            )));
        }
        output.write_all(signature)?;
        let mut bytes = signature.len() as u64;
        self.received(bytes);
        loop {
            let amount = response.read(buffer)?;
            if amount == 0 {
                break;
            }
            bytes += amount as u64;
            if expected.is_some_and(|length| bytes > length) {
                return Err(self.invalid("超出声明长度"));
            }
            output.write_all(&buffer[..amount])?;
            self.received(amount as u64);
        }
        if (matches!(kind, PartKind::TransportStream) && !bytes.is_multiple_of(188))
            || expected.is_some_and(|length| length != bytes)
        {
            return Err(self.invalid("不完整"));
        }
        Ok(())
    }

    fn invalid(&self, detail: &str) -> Failure {
        Failure::Transfer(format!(
            "{} 分片 {} {detail}",
            self.protocol,
            self.completed + 1
        ))
    }

    fn received(&mut self, bytes: u64) {
        self.bytes += bytes;
        if self.limit > 0 {
            let target = Duration::from_secs_f64(self.bytes as f64 / (self.limit as f64 * 1024.0));
            let pause = target.saturating_sub(self.started.elapsed());
            if !pause.is_zero() {
                thread::sleep(pause);
            }
        }
        self.report();
    }

    fn report(&mut self) {
        if self.last_report.elapsed() < Duration::from_millis(400) && self.completed != self.total {
            return;
        }
        let _ = self.events.send(Event::Progress(
            self.id.to_owned(),
            TaskPatch {
                progress: Some(0.95 * (self.completed as f32 / self.total as f32)),
                speed: Some(format!(
                    "{:.1} KiB/s",
                    self.bytes as f64 / 1024.0 / self.started.elapsed().as_secs_f64().max(0.001)
                )),
                size: Some(format!(
                    "{:.2} MiB · {}/{} 段",
                    self.bytes as f64 / 1_048_576.0,
                    self.completed,
                    self.total
                )),
                ..empty_patch()
            },
        ));
        self.last_report = Instant::now();
    }
}

#[derive(Clone, Copy)]
enum PartKind {
    TransportStream,
    Mp4Initialization,
    Mp4Segment,
}

impl PartKind {
    fn matches(self, header: &[u8]) -> bool {
        match self {
            Self::TransportStream => header[0] == 0x47 && header[188] == 0x47,
            Self::Mp4Initialization => matches!(&header[4..8], b"ftyp" | b"moov"),
            Self::Mp4Segment => matches!(
                &header[4..8],
                b"styp" | b"moof" | b"sidx" | b"emsg" | b"prft"
            ),
        }
    }
}
