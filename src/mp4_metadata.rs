//! Read the metadata of ordinary, self-contained ISO BMFF video files.
const VIDEO_BRANDS: &[[u8; 4]] = &[
    *b"isom", *b"iso2", *b"iso3", *b"iso4", *b"iso5", *b"iso6", *b"mp41", *b"mp42", *b"avc1",
    *b"hvc1", *b"hev1", *b"M4V ",
];

pub(crate) struct Metadata {
    pub height: u32,
    pub high_fps: bool,
    pub title: Option<String>,
}

pub(crate) enum Location<'a> {
    Movie(&'a [u8]),
    ReadAt { start: u64, size: Option<u64> },
}

pub(crate) fn locate(prefix: &[u8]) -> Option<Location<'_>> {
    let first = Header::read(prefix)?;
    let file_type = first.payload(prefix)?;
    if first.kind != *b"ftyp" || !VIDEO_BRANDS.contains(&file_type.get(..4)?.try_into().ok()?) {
        return None;
    }
    locate_movie(prefix, first.size)
}

fn locate_movie(bytes: &[u8], mut offset: u64) -> Option<Location<'_>> {
    loop {
        let next = bytes.get(usize::try_from(offset).ok()?..)?;
        let header = Header::read(next)?;
        let payload = header.payload(next);
        match &header.kind {
            b"moov" => {
                return Some(match payload {
                    Some(movie) => Location::Movie(movie),
                    None => Location::ReadAt {
                        start: offset,
                        size: Some(header.size),
                    },
                });
            }
            b"mdat" | b"free" | b"skip" | b"wide" => {
                offset = offset.checked_add(header.size)?;
                if offset >= bytes.len() as u64 {
                    return Some(Location::ReadAt {
                        start: offset,
                        size: None,
                    });
                }
            }
            _ => return None,
        }
    }
}

pub(crate) fn read_at(bytes: &[u8]) -> Option<Metadata> {
    match locate_movie(bytes, 0)? {
        Location::Movie(movie) => parse(movie),
        Location::ReadAt { .. } => None,
    }
}

pub(crate) fn parse(movie: &[u8]) -> Option<Metadata> {
    let mut video = None;
    let mut title = None;
    for atom in atoms(movie) {
        let (kind, data) = atom?;
        match &kind {
            b"mvex" | b"pssh" | b"cmov" | b"rmra" | b"meta" => return None,
            b"udta" => title = movie_title(data)?,
            b"trak" => {
                let media = child(data, b"mdia")?;
                let handler = child(media, b"hdlr")?.get(8..12)?;
                if handler == b"vide" {
                    if video.is_some() {
                        return None;
                    }
                    video = Some(video_description(media)?);
                } else if handler == b"soun" {
                    let (entry, sample, _) = sample_description(media)?;
                    if entry == *b"enca" || sample.get(6..8)? != [0, 1] {
                        return None;
                    }
                }
            }
            _ => {}
        }
    }
    let (height, high_fps) = video?;
    Some(Metadata {
        height,
        high_fps,
        title,
    })
}

fn video_description(media: &[u8]) -> Option<(u32, bool)> {
    let (entry, sample, table) = sample_description(media)?;
    if !matches!(
        &entry,
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01" | b"vp09" | b"mp4v"
    ) || sample.len() < 78
        || sample.get(6..8)? != [0, 1]
    {
        return None;
    }
    let width = u16::from_be_bytes(sample.get(24..26)?.try_into().ok()?);
    let height = u16::from_be_bytes(sample.get(26..28)?.try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    let clock = child(media, b"mdhd")?;
    let offset = match clock.first()? {
        0 => 12,
        1 => 20,
        _ => return None,
    };
    let timescale = u32_at(clock, offset)?;
    let (count, ticks) = sample_time(child(table, b"stts")?)?;
    let expected_count = u32_at(child(table, b"stsz")?, 8)?;
    if timescale == 0 || count == 0 || count != u64::from(expected_count) {
        return None;
    }
    let high_fps = u128::from(count) * u128::from(timescale) >= u128::from(ticks) * 50;
    Some((u32::from(height), high_fps))
}

fn sample_description(media: &[u8]) -> Option<([u8; 4], &[u8], &[u8])> {
    let minf = child(media, b"minf")?;
    let references = child(child(minf, b"dinf")?, b"dref")?;
    if u32_at(references, 0)? != 0 || u32_at(references, 4)? != 1 {
        return None;
    }
    let (kind, address) = one_atom(references.get(8..)?)?;
    if kind != *b"url " || address != [0, 0, 0, 1] {
        return None;
    }
    let table = child(minf, b"stbl")?;
    let description = child(table, b"stsd")?;
    if u32_at(description, 0)? != 0 || u32_at(description, 4)? != 1 {
        return None;
    }
    let (kind, sample) = one_atom(description.get(8..)?)?;
    Some((kind, sample, table))
}

fn sample_time(data: &[u8]) -> Option<(u64, u64)> {
    if u32_at(data, 0)? != 0 {
        return None;
    }
    let (entries, remainder) = data.get(8..)?.as_chunks::<8>();
    if entries.len() != u32_at(data, 4)? as usize || !remainder.is_empty() {
        return None;
    }
    entries
        .iter()
        .try_fold((0u64, 0u64), |(samples, ticks), entry| {
            let count = u64::from(u32_at(entry, 0)?);
            let delta = u64::from(u32_at(entry, 4)?);
            if count == 0 || delta == 0 {
                return None;
            }
            Some((
                samples.checked_add(count)?,
                ticks.checked_add(count * delta)?,
            ))
        })
}

fn movie_title(user_data: &[u8]) -> Option<Option<String>> {
    let mut title = None;
    for atom in atoms(user_data) {
        let (kind, data) = atom?;
        if kind == *b"\xa9nam" {
            return None; // Legacy QuickTime text tags need the external reader.
        }
        if kind != *b"meta" {
            continue;
        }
        if u32_at(data, 0)? != 0 {
            return None;
        }
        let children = data.get(4..)?;
        let handler = child(children, b"hdlr")?.get(8..12)?;
        if handler != b"mdir" {
            return None; // Keyed metadata has a different title mapping.
        }
        let list = child(children, b"ilst")?;
        if let Some(name) = child(list, b"\xa9nam") {
            let value = child(name, b"data")?;
            if u32_at(value, 0)? != 1 {
                return None;
            }
            let value = std::str::from_utf8(value.get(8..)?).ok()?;
            if !value.trim().is_empty() {
                title = Some(value.chars().take(200).collect());
            }
        }
    }
    Some(title)
}

struct Header {
    kind: [u8; 4],
    size: u64,
    width: usize,
}

impl Header {
    fn read(bytes: &[u8]) -> Option<Self> {
        let short = u32_at(bytes, 0)?;
        let kind = bytes.get(4..8)?.try_into().ok()?;
        let (size, width) = match short {
            0 => return None,
            1 => (u64::from_be_bytes(bytes.get(8..16)?.try_into().ok()?), 16),
            value => (u64::from(value), 8),
        };
        (size >= width as u64).then_some(Self { kind, size, width })
    }

    fn payload<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        bytes.get(self.width..usize::try_from(self.size).ok()?)
    }
}

fn atoms(mut bytes: &[u8]) -> impl Iterator<Item = Option<([u8; 4], &[u8])>> {
    std::iter::from_fn(move || {
        if bytes.is_empty() {
            return None;
        }
        let remaining = std::mem::take(&mut bytes);
        Some((|| {
            let header = Header::read(remaining)?;
            let payload = header.payload(remaining)?;
            bytes = remaining.get(usize::try_from(header.size).ok()?..)?;
            Some((header.kind, payload))
        })())
    })
}

fn one_atom(bytes: &[u8]) -> Option<([u8; 4], &[u8])> {
    let mut atoms = atoms(bytes);
    let value = atoms.next()??;
    atoms.next().is_none().then_some(value)
}

fn child<'a>(bytes: &'a [u8], wanted: &[u8; 4]) -> Option<&'a [u8]> {
    for atom in atoms(bytes) {
        let (kind, payload) = atom?;
        if &kind == wanted {
            return Some(payload);
        }
    }
    None
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
