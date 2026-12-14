pub(crate) mod frame;

use std::io::{self, Read, Seek, SeekFrom};

use serde::{Deserialize, Serialize};

pub(crate) const HEADER_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum AudioKind {
    Mp3,
    Wav,
    Flac,
    M4a,
    Aac,
    Ogg,
    Opus,
    Aiff,
    Ac3,
    Eac3,
}

impl AudioKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Flac => "flac",
            Self::M4a => "m4a",
            Self::Aac => "aac",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
            Self::Aiff => "aiff",
            Self::Ac3 => "ac3",
            Self::Eac3 => "eac3",
        }
    }

    pub fn recognized_extension(value: &str) -> bool {
        matches!(
            value,
            "mp3"
                | "wav"
                | "flac"
                | "m4a"
                | "m4b"
                | "aac"
                | "ogg"
                | "oga"
                | "opus"
                | "aiff"
                | "aif"
                | "ac3"
                | "eac3"
                | "ec3"
        )
    }

    pub fn recognized_type(value: &str) -> bool {
        matches!(
            value,
            "audio/mpeg"
                | "audio/mp3"
                | "audio/x-mp3"
                | "audio/wav"
                | "audio/wave"
                | "audio/x-wav"
                | "audio/vnd.wave"
                | "audio/flac"
                | "audio/x-flac"
                | "audio/mp4"
                | "audio/m4a"
                | "audio/x-m4a"
                | "audio/aac"
                | "audio/aacp"
                | "audio/x-aac"
                | "audio/ogg"
                | "application/ogg"
                | "audio/opus"
                | "audio/aiff"
                | "audio/x-aiff"
                | "audio/ac3"
                | "audio/eac3"
        )
    }

    pub fn demuxer(self) -> &'static str {
        match self {
            Self::M4a => "mov",
            Self::Opus => "ogg",
            other => other.extension(),
        }
    }

    pub fn from_probe(format: &str, codec: &str) -> Option<Self> {
        match (format.split(',').next()?, codec) {
            ("mp3", "mp3") => Some(Self::Mp3),
            ("wav", _) => Some(Self::Wav),
            ("flac", "flac") => Some(Self::Flac),
            ("mov", _) => Some(Self::M4a),
            ("aac", "aac") => Some(Self::Aac),
            ("ogg", "opus") => Some(Self::Opus),
            ("ogg", "vorbis" | "flac" | "speex") => Some(Self::Ogg),
            ("aiff", _) => Some(Self::Aiff),
            ("ac3", "ac3") => Some(Self::Ac3),
            ("eac3", "eac3") => Some(Self::Eac3),
            _ => None,
        }
    }

    pub fn matches(self, data: &[u8]) -> bool {
        match self {
            Self::Mp3 => frame::pair(data).is_some_and(|format| format.kind == self),
            Self::Ac3 | Self::Eac3 => frame::parse(data)
                .is_some_and(|frame| frame.format.kind == self && frame.bytes <= data.len()),
            Self::Wav => wav_header(data),
            Self::Flac => flac_channels(data).is_some(),
            Self::M4a => false, // BMFF validation shares the progressive MP4 reader.
            Self::Aac => {
                data.len() >= 7
                    && data[0] == 0xff
                    && data[1] & 0xf6 == 0xf0
                    && (data[2] >> 2) & 0x0f < 13
            }
            Self::Ogg | Self::Opus => {
                let Some(packet) = ogg_first_packet(data) else {
                    return false;
                };
                if self == Self::Opus {
                    packet.starts_with(b"OpusHead")
                } else {
                    [b"\x01vorbis".as_slice(), b"\x7fFLAC", b"Speex   "]
                        .iter()
                        .any(|header| packet.starts_with(header))
                }
            }
            Self::Aiff => {
                data.starts_with(b"FORM") && matches!(data.get(8..12), Some(b"AIFF" | b"AIFC"))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct AudioSource {
    pub kind: AudioKind,
    pub channels: u16,
    pub exact_conversion: bool,
}

pub(crate) fn inspect(data: &[u8]) -> Option<AudioSource> {
    let data = data.get(tag_offset(data)?..)?;
    let (kind, channels, exact_conversion) = if let Some((channels, pcm16)) = wav_parameters(data) {
        (AudioKind::Wav, channels, pcm16)
    } else if let Some(channels) = flac_channels(data) {
        (AudioKind::Flac, channels, false)
    } else {
        let format = frame::pair(data)?;
        match format.kind {
            AudioKind::Mp3 => (format.kind, format.layout, true),
            AudioKind::Ac3 | AudioKind::Eac3 => (format.kind, format.dolby_channels(), false),
            _ => return None,
        }
    };
    Some(AudioSource {
        kind,
        channels,
        exact_conversion,
    })
}

pub(crate) fn file_prefix(file: &mut (impl Read + Seek)) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    file.by_ref()
        .take(HEADER_BYTES as u64)
        .read_to_end(&mut data)?;
    if let Some(offset @ 1..) = tag_offset(&data) {
        file.seek(SeekFrom::Start(offset as u64))?;
        data.clear();
        file.take(HEADER_BYTES as u64).read_to_end(&mut data)?;
    }
    Ok(data)
}

fn tag_offset(data: &[u8]) -> Option<usize> {
    if !data.starts_with(b"ID3") {
        return Some(0);
    }
    let flags = *data.get(5)?;
    let version = *data.get(3)?;
    if !(2..=4).contains(&version) {
        return None;
    }
    let size = data.get(6..10)?.iter().try_fold(0usize, |size, &byte| {
        (byte < 128).then_some((size << 7) | usize::from(byte))
    })?;
    Some(
        10 + size
            + if version == 4 && flags & 0x10 != 0 {
                10
            } else {
                0
            },
    )
}

fn wav_header(data: &[u8]) -> bool {
    matches!(data.get(..4), Some(b"RIFF" | b"RF64" | b"BW64" | b"RIFX"))
        && data.get(8..12) == Some(b"WAVE")
}

fn wav_parameters(data: &[u8]) -> Option<(u16, bool)> {
    if !wav_header(data) || data.starts_with(b"RIFX") {
        return None;
    }
    let mut chunks = data.get(12..)?;
    let mut properties = None;
    while let Some(header) = chunks.first_chunk::<8>() {
        let name = &header[..4];
        let size = usize::try_from(u32::from_le_bytes(header[4..8].try_into().ok()?)).ok()?;
        if name == b"data" {
            return properties.filter(|_| size > 0);
        }
        if name == b"fmt " && size >= 16 {
            let fmt = chunks.get(8..24)?;
            let codec = u16::from_le_bytes(fmt[..2].try_into().ok()?);
            let channels = u16::from_le_bytes(fmt[2..4].try_into().ok()?);
            let rate = u32::from_le_bytes(fmt[4..8].try_into().ok()?);
            let align = u16::from_le_bytes(fmt[12..14].try_into().ok()?);
            let bits = u16::from_le_bytes(fmt[14..16].try_into().ok()?);
            if codec != 1
                || channels == 0
                || rate == 0
                || bits == 0
                || align != channels.checked_mul(bits.div_ceil(8))?
            {
                return None;
            }
            properties = Some((channels, bits == 16));
        }
        chunks = chunks.get((8usize.checked_add(size)?.checked_add(size % 2)?)..)?;
    }
    None
}

fn flac_channels(data: &[u8]) -> Option<u16> {
    if data.len() < 42
        || !data.starts_with(b"fLaC")
        || data[4] & 0x7f != 0
        || data[5..8] != [0, 0, 34]
    {
        return None;
    }
    let meta = u64::from_be_bytes(data[18..26].try_into().ok()?);
    (meta >> 44 > 0).then_some((((meta >> 41) & 7) + 1) as u16)
}

fn ogg_first_packet(data: &[u8]) -> Option<&[u8]> {
    if !data.starts_with(b"OggS\0") {
        return None;
    }
    let count = usize::from(*data.get(26)?);
    let pages = data.get(27..27 + count)?;
    let first = usize::from(*pages.first()?);
    data.get(27 + count..27 + count + first)
}
