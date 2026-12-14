//! Metadata near the start of a WebM or Matroska file.
use serde::{Deserialize, Serialize};

const EBML: u32 = 0x1A45DFA3;
const SEGMENT: u32 = 0x18538067;
const INFO: u32 = 0x1549A966;
const TRACKS: u32 = 0x1654AE6B;
const CLUSTER: u32 = 0x1F43B675;
const TRACK_ENTRY: u32 = 0xAE;
const CODEC_ID: u32 = 0x86;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Container {
    Webm,
    Mkv,
}

impl Container {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Webm => "webm",
            Self::Mkv => "mkv",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Audio {
    Aac,
    Mp3,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub container: Container,
    pub height: u32,
    pub avc: bool,
    pub audio: Option<Audio>,
}

pub(crate) struct Metadata {
    pub source: Source,
    pub title: Option<String>,
    pub high_fps: bool,
}

pub(crate) fn container(bytes: &[u8]) -> Option<Container> {
    let (header, _) = expect(EBML, bytes)?;
    doctype(header)
}

fn doctype(header: &[u8]) -> Option<Container> {
    match std::str::from_utf8(field(header, 0x4282)?)
        .ok()?
        .trim_end_matches('\0')
    {
        "webm" => Some(Container::Webm),
        "matroska" => Some(Container::Mkv),
        _ => None,
    }
}

pub(crate) fn inspect(bytes: &[u8]) -> Option<Metadata> {
    let (ebml, mut rest) = expect(EBML, bytes)?;
    let container = doctype(ebml)?;
    // Global padding may separate the EBML header from the Segment.
    let mut segment = loop {
        let (id, size, body) = header(rest)?;
        if id == SEGMENT {
            break size.map_or(body, |size| &body[..size.min(body.len() as u64) as usize]);
        }
        if !matches!(id, 0xEC | 0xBF) {
            return None;
        }
        rest = body.get(usize::try_from(size?).ok()?..)?;
    };
    let mut info = None;
    let mut tracks = None;
    while let Some((id, data, next)) = element(segment) {
        match id {
            INFO => info = Some(data),
            TRACKS => tracks = Some(data),
            CLUSTER => break,
            _ => {}
        }
        if info.is_some() && tracks.is_some() {
            break;
        }
        segment = next;
    }
    let title = field(info?, 0x7BA9)
        .and_then(|raw| std::str::from_utf8(raw).ok())
        .map(|title| title.trim_end_matches('\0').trim())
        .filter(|title| !title.is_empty())
        .map(|title| title.chars().take(200).collect());

    let mut entries = tracks?;
    let mut video = None;
    let mut audio = None;
    while !entries.is_empty() {
        let (id, entry, next) = element(entries)?;
        entries = next;
        if id != TRACK_ENTRY {
            continue;
        }
        let kind = unsigned(field(entry, 0x83)?)?;
        if !matches!(kind, 1 | 2) {
            continue;
        }
        if field(entry, 0xB9).map(unsigned).unwrap_or(Some(1)) != Some(1)
            || field(entry, 0x6D80).is_some()
        {
            return None;
        }
        let codec = field(entry, CODEC_ID)?;
        if kind == 1 {
            if video.is_some() || !codec.starts_with(b"V_") {
                return None;
            }
            let description = field(entry, 0xE0)?;
            let width = unsigned(field(description, 0xB0)?)?;
            let height = u32::try_from(unsigned(field(description, 0xBA)?)?).ok()?;
            if width == 0 || height == 0 {
                return None;
            }
            let high_fps = field(entry, 0x23E383)
                .and_then(unsigned)
                .is_some_and(|duration| (1..=20_000_000).contains(&duration));
            video = Some((height, codec == b"V_MPEG4/ISO/AVC", high_fps));
        } else if audio.is_none() {
            audio = Some(match codec {
                b"A_AAC" => Audio::Aac,
                b"A_MPEG/L3" => Audio::Mp3,
                _ if codec.starts_with(b"A_") => Audio::Other,
                _ => return None,
            });
        }
    }
    let (height, avc, high_fps) = video?;
    Some(Metadata {
        source: Source {
            container,
            height,
            avc,
            audio,
        },
        title,
        high_fps,
    })
}

fn expect(id: u32, bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (actual, data, next) = element(bytes)?;
    (actual == id).then_some((data, next))
}

fn field(mut bytes: &[u8], wanted: u32) -> Option<&[u8]> {
    while let Some((id, data, next)) = element(bytes) {
        if id == wanted {
            return Some(data);
        }
        bytes = next;
    }
    None
}

fn element(bytes: &[u8]) -> Option<(u32, &[u8], &[u8])> {
    let (id, size, body) = header(bytes)?;
    let (data, next) = body.split_at_checked(usize::try_from(size?).ok()?)?;
    Some((id, data, next))
}

fn header(bytes: &[u8]) -> Option<(u32, Option<u64>, &[u8])> {
    let id = vint(bytes, 4)?;
    let sizes = bytes.get(id.len()..)?;
    let size = vint(sizes, 8)?;
    let marker = 0x80 >> (size.len() - 1);
    let mut number = u64::from(size[0] & (marker - 1));
    for byte in &size[1..] {
        number = (number << 8) | u64::from(*byte);
    }
    let size_value = (number != (1 << (7 * size.len())) - 1).then_some(number);
    Some((unsigned(id)? as u32, size_value, sizes.get(size.len()..)?))
}

fn vint(bytes: &[u8], max: usize) -> Option<&[u8]> {
    let width = bytes.first()?.leading_zeros() as usize + 1;
    if width > max {
        return None;
    }
    bytes.get(..width)
}

fn unsigned(bytes: &[u8]) -> Option<u64> {
    if bytes.len() > 8 {
        return None;
    }
    Some(
        bytes
            .iter()
            .fold(0, |value, byte| (value << 8) | u64::from(*byte)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ebml_header_distinguishes_container_from_complete_video_metadata() {
        let header = b"\x1A\x45\xDF\xA3\x87\x42\x82\x84webm";
        assert_eq!(container(header), Some(Container::Webm));
        assert!(inspect(header).is_none());
        let mut truncated = header.to_vec();
        truncated.extend_from_slice(b"\x18\x53\x80\x67\xFF\x16\x54\xAE\x6B\x84\xAE");
        assert!(inspect(&truncated).is_none());
        assert!(container(b"\x1A\x45\xDF\xA3\xFF\x42\x82\x84webm").is_none());
    }
}
