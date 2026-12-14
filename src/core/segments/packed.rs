use std::io::{BufRead, BufReader, ErrorKind, Read, Write};

use super::Failure;
use crate::audio_format::{
    AudioKind,
    frame::{self, Format},
};

const CLOCK: u64 = 1 << 33;
const OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";

pub(in crate::core) struct PackedAudio {
    format: Format,
    first_pts: u64,
    samples: u64,
    constant_bitrate: Option<u16>,
}

impl PackedAudio {
    pub(in crate::core) fn demuxer(&self) -> &'static str {
        self.format.kind.demuxer()
    }

    pub(in crate::core) fn mp3_channels(&self) -> Option<u16> {
        (self.format.kind == AudioKind::Mp3).then_some(self.format.layout)
    }

    pub(in crate::core) fn direct_mp3(&self, channels: u16) -> bool {
        self.mp3_channels() == Some(channels) && self.constant_bitrate.is_some()
    }
}

pub(super) fn copy(
    source: &mut impl Read,
    output: &mut impl Write,
    previous: Option<PackedAudio>,
    mut received: impl FnMut(u64),
) -> Result<PackedAudio, Failure> {
    // The caller consumed the three-byte ID3 signature. No network response
    // or decoded segment is buffered in full.
    let mut reader = BufReader::new(source);
    let (pts, tag_bytes) = timestamp(&mut reader)?;
    received(tag_bytes as u64);
    if let Some(track) = &previous {
        let elapsed = (u128::from(track.samples) * 90_000) / u128::from(track.format.rate);
        let expected = (track.first_pts + (elapsed % u128::from(CLOCK)) as u64) % CLOCK;
        let distance = pts.abs_diff(expected);
        // Some packagers round timestamps to milliseconds. Bound total drift
        // against the first sample; an entire missing frame exceeds this window.
        if distance.min(CLOCK - distance) > 90 {
            return Err(unsupported("分片时间戳不连续"));
        }
    }
    let mut track = previous;
    let mut data = [0u8; 8192]; // ADTS has a 13-bit frame length.
    if reader.fill_buf()?.is_empty() {
        return Err(invalid("缺少音频帧"));
    }
    while !reader.fill_buf()?.is_empty() {
        read_frame_bytes(&mut reader, &mut data[..7])?;
        let frame = frame::parse(&data[..7]).ok_or_else(|| unsupported("未知音频帧"))?;
        let rest = data
            .get_mut(7..frame.bytes)
            .ok_or_else(|| invalid("帧长度无效"))?;
        read_frame_bytes(&mut reader, rest)?;
        let packet = &data[..frame.bytes];
        // A per-file MP3 seek table or gapless header describes a different
        // timeline. Leave it to the compatibility demuxer.
        if frame.format.kind == AudioKind::Mp3 && mp3_seek_header(packet) {
            return Err(unsupported("包含独立 MP3 文件索引"));
        }
        let track = track.get_or_insert(PackedAudio {
            format: frame.format,
            first_pts: pts,
            samples: 0,
            constant_bitrate: Some(frame.bitrate),
        });
        if track.format != frame.format {
            return Err(unsupported("音频参数中途改变"));
        }
        track.samples += u64::from(frame.samples);
        track.constant_bitrate = track.constant_bitrate.filter(|rate| *rate == frame.bitrate);
        output.write_all(packet)?;
        received(frame.bytes as u64);
    }
    track.ok_or_else(|| invalid("缺少音频帧"))
}

fn invalid(detail: &str) -> Failure {
    Failure::Transfer(format!("HLS 音频分片无效：{detail}"))
}

fn read_frame_bytes(reader: &mut impl Read, bytes: &mut [u8]) -> Result<(), Failure> {
    reader.read_exact(bytes).map_err(|error| {
        if error.kind() == ErrorKind::UnexpectedEof {
            invalid("音频帧不完整")
        } else {
            Failure::from(error)
        }
    })
}

fn unsupported(detail: &str) -> Failure {
    Failure::Unsupported(format!("HLS 音频分片需要兼容模式：{detail}"))
}

fn synchsafe(bytes: &[u8]) -> Option<usize> {
    bytes.iter().try_fold(0, |size, &byte| {
        (byte < 128).then_some((size << 7) | usize::from(byte))
    })
}

fn timestamp(reader: &mut impl Read) -> Result<(u64, usize), Failure> {
    let mut header = [0; 7];
    reader.read_exact(&mut header)?;
    if !matches!(header[..3], [3 | 4, 0, 0]) {
        return Err(unsupported("ID3 版本或标志"));
    }
    let length = synchsafe(&header[3..]).ok_or_else(|| invalid("ID3 标签长度"))?;
    if length > 64 * 1024 {
        return Err(unsupported("大型 ID3 标签"));
    }
    let mut tag = vec![0; length];
    reader.read_exact(&mut tag)?;
    let frame_size = OWNER.len() + 8;
    let end = 10 + frame_size;
    if tag.len() < end || &tag[..4] != b"PRIV" {
        return Err(unsupported("缺少 ID3 时间戳"));
    }
    // The timestamp frame is shorter than 128 bytes, so ID3v2.3 and
    // v2.4 encode this particular frame size identically.
    if tag[4..8] != (frame_size as u32).to_be_bytes()
        || tag[8..10] != [0, 0]
        || &tag[10..end - 8] != OWNER
        || tag[end..].iter().any(|byte| *byte != 0)
    {
        return Err(unsupported("附加 ID3 元数据或时间戳格式"));
    }
    let pts = u64::from_be_bytes(tag[end - 8..end].try_into().expect("eight timestamp bytes"));
    if pts >= CLOCK {
        return Err(invalid("时间戳超出 33 位"));
    }
    Ok((pts, length + 10))
}

fn mp3_seek_header(data: &[u8]) -> bool {
    let mono = data[3] >> 6 == 3;
    let side_info = match ((data[1] >> 3) & 3 == 3, mono) {
        (true, false) => 32,
        (true, true) | (false, false) => 17,
        (false, true) => 9,
    };
    [4 + side_info, 6 + side_info]
        .into_iter()
        .any(|i| matches!(data.get(i..i + 4), Some(b"Info" | b"Xing")))
        || data.get(36..40) == Some(b"VBRI")
}
