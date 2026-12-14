use super::AudioKind;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Format {
    pub kind: AudioKind,
    pub rate: u32,
    // AAC profile and channel configuration, Dolby channel mode, or MP3 channel count.
    pub layout: u16,
}

pub(crate) struct Frame {
    pub format: Format,
    pub bytes: usize,
    pub samples: u16,
    pub bitrate: u16,
}

pub(crate) fn pair(data: &[u8]) -> Option<Format> {
    let first = parse(data)?;
    let next = parse(data.get(first.bytes..)?)?;
    (first.format == next.format).then_some(first.format)
}

impl Format {
    pub(super) fn dolby_channels(self) -> u16 {
        let channels = [2, 1, 2, 3, 3, 4, 4, 5];
        channels[usize::from(self.layout >> 1)] + (self.layout & 1)
    }
}

fn mp3_frame(data: &[u8]) -> Option<Frame> {
    let [head, flags, rates, mode] = *data.first_chunk::<4>()?;
    if head != 0xff || flags & 0xe6 != 0xe2 {
        return None;
    }
    let version = (flags >> 3) & 3;
    let sample = (rates >> 2) & 3;
    let base = *[44100usize, 48000, 32000].get(usize::from(sample))?;
    let hz = base
        / match version {
            3 => 1,
            2 => 2,
            0 => 4,
            _ => return None,
        };
    let bitrate = usize::from(rates >> 4).checked_sub(1)?;
    let table = if version == 3 {
        [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ]
    } else {
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let kbps = *table.get(bitrate)?;
    let length =
        kbps * if version == 3 { 144_000 } else { 72_000 } / hz + usize::from((rates >> 1) & 1);
    Some(Frame {
        bytes: length,
        format: Format {
            kind: AudioKind::Mp3,
            rate: hz as u32,
            layout: if mode >> 6 == 3 { 1 } else { 2 },
        },
        samples: if version == 3 { 1152 } else { 576 },
        bitrate: kbps as u16,
    })
}

pub(crate) fn parse(data: &[u8]) -> Option<Frame> {
    match data.first()? {
        0xff if data.get(1)? & 0xf6 == 0xf0 => adts(data.first_chunk()?),
        0xff => mp3_frame(data),
        0x0b if data.get(1) == Some(&0x77) => dolby(data.first_chunk()?),
        _ => None,
    }
}

fn adts(data: &[u8; 7]) -> Option<Frame> {
    let rates = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let rate = *rates.get(usize::from(data[2] >> 2 & 15))?;
    let channels = (data[2] & 1) << 2 | data[3] >> 6;
    let bytes =
        usize::from(data[3] & 3) << 11 | usize::from(data[4]) << 3 | usize::from(data[5] >> 5);
    let header = if data[1] & 1 != 0 { 7 } else { 9 };
    (channels != 0 && bytes > header).then_some(Frame {
        format: Format {
            kind: AudioKind::Aac,
            rate,
            layout: u16::from((data[2] >> 6) << 3 | channels),
        },
        bytes,
        samples: 1024 * u16::from(1 + (data[6] & 3)),
        bitrate: 0,
    })
}

fn dolby(data: &[u8; 7]) -> Option<Frame> {
    let rates = [48000, 44100, 32000];
    let code = usize::from(data[4] >> 6);
    let bsid = data[5] >> 3;
    if bsid <= 10 {
        let size_code = usize::from(data[4] & 63);
        let rates_kbps = [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
        ];
        let kbps = rates_kbps.get(size_code >> 1)?;
        let rate = rates.get(code)? >> bsid.saturating_sub(8);
        let bytes = match code {
            0 => kbps * 4,
            1 => 2 * (320 * kbps / 147 + size_code % 2),
            _ => kbps * 6,
        };
        let mode = data[6] >> 5;
        let mixed = u8::from(mode == 2 || mode & 1 != 0 && mode != 1) + u8::from(mode & 4 != 0);
        let lfe = (data[6] >> (4 - 2 * mixed)) & 1;
        return Some(Frame {
            format: Format {
                kind: AudioKind::Ac3,
                rate,
                layout: u16::from(mode << 1 | lfe),
            },
            bytes,
            samples: 1536,
            bitrate: 0,
        });
    }
    // A dependent E-AC-3 substream shares samples with its parent.
    if bsid > 16 || data[2] >> 3 != 0 {
        return None;
    }
    let blocks = usize::from(data[4] >> 4 & 3);
    let (rate, samples) = if code == 3 {
        (rates.get(blocks)? / 2, 1536)
    } else {
        (rates[code], [256, 512, 768, 1536][blocks])
    };
    let bytes = 2 * (1 + ((usize::from(data[2] & 7) << 8) | usize::from(data[3])));
    (bytes > data.len()).then_some(Frame {
        format: Format {
            kind: AudioKind::Eac3,
            rate,
            layout: u16::from(data[4] & 15),
        },
        bytes,
        samples,
        bitrate: 0,
    })
}
