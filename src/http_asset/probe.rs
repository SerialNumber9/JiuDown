use std::{io::Read, time::Duration};

use reqwest::{
    StatusCode,
    blocking::{Client, RequestBuilder, Response},
    header::{ACCEPT_ENCODING, CONTENT_RANGE, CONTENT_TYPE, HeaderMap, RANGE},
};

use crate::{
    audio_format::{AudioKind, AudioSource, HEADER_BYTES},
    matroska,
    model::{Config, Link},
    mp4_metadata::{self, Location, Metadata},
    resource_format::{self, FileSignature, Signature},
};

use super::{client, filename, identity_encoding, is_attachment, response_filename, with_referer};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Representation {
    File,
    Torrent,
    Hls,
    Dash,
    Feed,
    DirectMp4,
    DirectMatroska,
    DirectAudio,
    Media,
    #[default]
    Unknown,
}

#[derive(Default)]
pub(crate) struct Inspection {
    pub representation: Representation,
    pub file: Option<FileSignature>,
    pub name: Option<String>,
    pub audio: Option<AudioSource>,
    pub mp4: Option<Metadata>,
    pub matroska: Option<matroska::Metadata>,
    pub prefix_checked: bool,
    pub fallback_file: bool,
}

impl Inspection {
    fn reported(representation: Representation, response: &Response) -> Self {
        Self {
            representation,
            name: (representation == Representation::File).then(|| {
                response_filename(response.headers())
                    .unwrap_or_else(|| filename(response.url().as_str()))
            }),
            ..Self::default()
        }
    }
}

pub(crate) fn inspect(link: &Link, config: &Config) -> Result<Inspection, String> {
    let http = client(config, Duration::from_secs(8))?;
    let response = with_referer(http.head(&link.url), link)
        .send()
        .map_err(|error| error.without_url().to_string())?;
    let mut previous = Inspection::default();
    if response.status().is_success() {
        let (reported, ambiguous) = header_evidence(response.headers());
        previous = Inspection::reported(reported, &response);
        if !ambiguous {
            return Ok(previous);
        }
    } else if !matches!(response.status().as_u16(), 403 | 405 | 501) {
        return Ok(previous);
    }
    drop(response);
    let mut response = match prefix_request(&http, link).send() {
        Ok(response) if response.status().is_success() => response,
        _ => return Ok(previous),
    };
    let inspection = match inspect_response(&mut response) {
        Err(range_error) if response.status() == StatusCode::PARTIAL_CONTENT => {
            drop(response);
            let mut full = with_referer(http.get(&link.url), link)
                .header(ACCEPT_ENCODING, "identity")
                .send()
                .map_err(|error| error.without_url().to_string())?;
            if full.status() != StatusCode::OK {
                return Err(range_error);
            }
            inspect_response(&mut full)
        }
        result => result,
    };
    inspection.map(|(inspection, _)| inspection)
}

pub(crate) fn inspect_response(response: &mut Response) -> Result<(Inspection, Vec<u8>), String> {
    let (reported, ambiguous) = header_evidence(response.headers());
    let mut result = Inspection::reported(reported, response);
    if !ambiguous || !identity_encoding(response) {
        return Ok((result, Vec::new()));
    }
    let bytes = read_prefix(response)?;
    result.prefix_checked = true;
    result.representation = match resource_format::signature(&bytes) {
        Some(Signature::File(kind)) => {
            let name = result
                .name
                .take()
                .unwrap_or_else(|| filename(response.url().as_str()));
            result.name = Some(kind.filename(&name));
            result.file = Some(kind);
            Representation::File
        }
        Some(Signature::Hls) => Representation::Hls,
        Some(Signature::Dash) => Representation::Dash,
        Some(Signature::Feed) => Representation::Feed,
        Some(Signature::Mp4) => {
            if let Some(Location::Movie(movie)) = mp4_metadata::locate(&bytes) {
                result.mp4 = mp4_metadata::parse(movie);
            }
            Representation::DirectMp4
        }
        Some(Signature::Matroska) => {
            result.matroska = matroska::inspect(&bytes);
            Representation::DirectMatroska
        }
        Some(Signature::Audio(audio)) => {
            result.audio = audio;
            Representation::DirectAudio
        }
        Some(Signature::Torrent) => Representation::Torrent,
        Some(Signature::Html) => Representation::Unknown,
        None => reported,
    };
    result.fallback_file = reported == Representation::File
        && matches!(
            result.representation,
            Representation::DirectMp4
                | Representation::DirectMatroska
                | Representation::DirectAudio
                | Representation::Dash
                | Representation::Hls
                | Representation::Feed
        );
    Ok((result, bytes))
}

fn header_evidence(headers: &HeaderMap) -> (Representation, bool) {
    let mime = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let representation = match mime.as_str() {
        "application/x-bittorrent" => Representation::Torrent,
        "application/vnd.apple.mpegurl"
        | "application/x-mpegurl"
        | "application/mpegurl"
        | "audio/mpegurl"
        | "audio/x-mpegurl" => Representation::Hls,
        "video/mp4" => Representation::DirectMp4,
        "video/webm"
        | "video/x-matroska"
        | "video/matroska"
        | "application/x-matroska"
        | "application/matroska" => Representation::DirectMatroska,
        "application/dash+xml" => Representation::Dash,
        "application/rss+xml" | "application/atom+xml" | "application/feed+json"
            if !is_attachment(headers) =>
        {
            Representation::Feed
        }
        value if AudioKind::recognized_type(value) => Representation::DirectAudio,
        value if value.starts_with("audio/") || value.starts_with("video/") => {
            Representation::Media
        }
        _ if is_attachment(headers) => Representation::File,
        "" | "unknown/unknown" => return (Representation::Unknown, true),
        "application/octet-stream"
        | "binary/octet-stream"
        | "text/plain"
        | "application/json"
        | "application/xml"
        | "text/xml" => return (Representation::File, true),
        value
            if matches!(
                crate::resource_type::mime_kind(value),
                Some("file" | "image")
            ) =>
        {
            Representation::File
        }
        _ => Representation::Unknown,
    };
    (representation, false)
}

pub(crate) fn prefix_request(http: &Client, link: &Link) -> RequestBuilder {
    with_referer(http.get(&link.url), link)
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, format!("bytes=0-{}", HEADER_BYTES - 1))
}

pub(crate) fn read_prefix(response: &mut Response) -> Result<Vec<u8>, String> {
    if !identity_encoding(response) {
        return Err("文件头探测需要原始传输".to_owned());
    }
    let expected = match response.status() {
        StatusCode::OK => None,
        StatusCode::PARTIAL_CONTENT => {
            let size = response
                .headers()
                .get(CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("bytes 0-"))
                .and_then(|value| value.split_once('/'))
                .and_then(|(end, total)| {
                    let end = end.parse::<u64>().ok()?;
                    (end < HEADER_BYTES as u64
                        && (total == "*" || total.parse::<u64>().is_ok_and(|size| size > end)))
                    .then_some(end + 1)
                })
                .ok_or("服务器返回无效的文件头范围")?;
            if response
                .content_length()
                .is_some_and(|length| length != size)
            {
                return Err("文件头范围与响应长度不一致".to_owned());
            }
            Some(size)
        }
        _ => return Err("服务器未返回可解析的文件头".to_owned()),
    };
    let mut bytes = Vec::new();
    response
        .take(expected.unwrap_or(HEADER_BYTES as u64))
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if expected.is_some_and(|size| size != bytes.len() as u64) {
        return Err("服务器返回了不完整的文件头".to_owned());
    }
    Ok(bytes)
}
