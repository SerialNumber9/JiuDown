use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::audio_format::{self, AudioKind, AudioSource};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum FileSignature {
    Pdf,
    Zip,
    SevenZip,
    Rar,
    Gzip,
    Xz,
    Png,
    Jpeg,
    Gif,
    Webp,
    Tiff,
    Avif,
    Heic,
}

impl FileSignature {
    fn extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::Rar => "rar",
            Self::Gzip => "gz",
            Self::Xz => "xz",
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Webp => "webp",
            Self::Tiff => "tif",
            Self::Avif => "avif",
            Self::Heic => "heic",
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Self::Png
            | Self::Jpeg
            | Self::Gif
            | Self::Webp
            | Self::Tiff
            | Self::Avif
            | Self::Heic => "image",
            _ => "file",
        }
    }

    pub fn filename(self, name: &str) -> String {
        let extension = Path::new(name).extension().and_then(|ext| ext.to_str());
        if extension.is_none_or(|ext| {
            ["bin", "download", "dat"]
                .iter()
                .any(|generic| generic.eq_ignore_ascii_case(ext))
        }) {
            let mut filename = PathBuf::from(name);
            filename.set_extension(self.extension());
            filename.to_string_lossy().into_owned()
        } else {
            name.to_owned()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signature {
    File(FileSignature),
    Hls,
    Dash,
    Feed,
    Mp4,
    Matroska,
    Audio(Option<AudioSource>),
    Torrent,
    Html,
}

pub(crate) fn signature(bytes: &[u8]) -> Option<Signature> {
    if let Some(kind) = binary_file(bytes) {
        return Some(Signature::File(kind));
    }
    if let Some(brand) = iso_brand(bytes) {
        return Some(match brand {
            b"avif" | b"avis" => Signature::File(FileSignature::Avif),
            b"heic" | b"heix" | b"hevc" | b"hevx" => Signature::File(FileSignature::Heic),
            b"M4A " | b"M4B " => Signature::Audio(None),
            _ => Signature::Mp4,
        });
    }
    if crate::matroska::container(bytes).is_some() {
        return Some(Signature::Matroska);
    }
    if let Some(audio) = audio_format::inspect(bytes) {
        return Some(Signature::Audio(Some(audio)));
    }
    if [AudioKind::Opus, AudioKind::Ogg, AudioKind::Aiff]
        .iter()
        .any(|kind| kind.matches(bytes))
        || audio_format::frame::pair(bytes).is_some_and(|format| format.kind == AudioKind::Aac)
    {
        return Some(Signature::Audio(None));
    }
    if torrent(bytes) {
        return Some(Signature::Torrent);
    }
    let text = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    if text.starts_with(b"{")
        && text
            .windows(b"https://jsonfeed.org/version/1".len())
            .any(|part| part == b"https://jsonfeed.org/version/1")
    {
        return Some(Signature::Feed);
    }
    let mut lines = text.split(|byte| *byte == b'\n');
    if lines
        .next()
        .is_some_and(|line| line.trim_ascii_end() == b"#EXTM3U")
        && lines.any(|line| line.starts_with(b"#EXT-X-"))
    {
        return Some(Signature::Hls);
    }
    let (root, tag) = xml_root(text)?;
    let local_name = root.rsplit(|byte| *byte == b':').next().unwrap_or(root);
    if root == b"rss"
        || (matches!(local_name, b"feed" | b"entry")
            && tag
                .windows(b"http://www.w3.org/2005/Atom".len())
                .any(|part| part == b"http://www.w3.org/2005/Atom"))
    {
        return Some(Signature::Feed);
    }
    if (root == b"MPD" || root.ends_with(b":MPD"))
        && tag
            .windows(b"urn:mpeg:dash:schema:mpd:2011".len())
            .any(|part| part == b"urn:mpeg:dash:schema:mpd:2011")
    {
        return Some(Signature::Dash);
    }
    if [b"html".as_slice(), b"head", b"body"]
        .iter()
        .any(|name| root.eq_ignore_ascii_case(name))
        || root.eq_ignore_ascii_case(b"!doctype")
            && tag.get(root.len()..).is_some_and(|rest| {
                rest.split(|byte| byte.is_ascii_whitespace())
                    .find(|word| !word.is_empty())
                    .is_some_and(|word| word.eq_ignore_ascii_case(b"html"))
            })
    {
        return Some(Signature::Html);
    }
    None
}

fn binary_file(bytes: &[u8]) -> Option<FileSignature> {
    use FileSignature::*;
    [
        (b"%PDF-".as_slice(), Pdf),
        (b"PK\x03\x04", Zip),
        (b"PK\x05\x06", Zip),
        (b"7z\xbc\xaf\x27\x1c", SevenZip),
        (b"Rar!\x1a\x07\x00", Rar),
        (b"Rar!\x1a\x07\x01\x00", Rar),
        (b"\x1f\x8b\x08", Gzip),
        (b"\xfd7zXZ\x00", Xz),
        (b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR", Png),
        (b"\xff\xd8\xff", Jpeg),
        (b"GIF87a", Gif),
        (b"GIF89a", Gif),
        (b"II\x2a\x00", Tiff),
        (b"MM\x00\x2a", Tiff),
    ]
    .into_iter()
    .find_map(|(magic, kind)| bytes.starts_with(magic).then_some(kind))
    .or_else(|| {
        (bytes.starts_with(b"RIFF")
            && matches!(
                bytes.get(8..16),
                Some(b"WEBPVP8 " | b"WEBPVP8L" | b"WEBPVP8X")
            ))
        .then_some(Webp)
    })
}

fn iso_brand(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.get(4..8)? != b"ftyp" {
        return None;
    }
    let size = u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    if !(16..=bytes.len()).contains(&size) {
        return None;
    }
    let brand = bytes.get(8..12)?;
    if [
        b"avif", b"avis", b"heic", b"heix", b"hevc", b"hevx", b"M4A ", b"M4B ", b"isom", b"iso2",
        b"iso4", b"iso5", b"iso6", b"avc1", b"mp41", b"mp42", b"dash", b"MSNV",
    ]
    .contains(&&brand.try_into().ok()?)
    {
        Some(brand)
    } else {
        None
    }
}

fn xml_root(mut data: &[u8]) -> Option<(&[u8], &[u8])> {
    if let Some(rest) = data.strip_prefix(b"<?xml") {
        let end = rest.windows(2).position(|window| window == b"?>")?;
        data = rest.get(end + 2..)?.trim_ascii_start();
    }
    while let Some(rest) = data.strip_prefix(b"<!--") {
        let end = rest.windows(3).position(|window| window == b"-->")?;
        data = rest.get(end + 3..)?.trim_ascii_start();
    }
    let content = data.strip_prefix(b"<")?;
    let tag_end = content.iter().position(|byte| *byte == b'>')?;
    let tag = &content[..tag_end];
    let end = tag
        .iter()
        .position(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        .unwrap_or(tag.len());
    Some((&tag[..end], tag))
}

fn torrent(data: &[u8]) -> bool {
    fn probe(mut data: &[u8]) -> Option<bool> {
        data = data.strip_prefix(b"d")?;
        while !data.starts_with(b"e") {
            let (key, rest) = bencode_string(data)?;
            if key == b"info" {
                let mut info = rest.strip_prefix(b"d")?;
                let mut name = false;
                let mut piece_length = false;
                let mut pieces = false;
                while !info.starts_with(b"e") {
                    let (key, value) = bencode_string(info)?;
                    name |= key == b"name"
                        && bencode_string(value).is_some_and(|(name, _)| !name.is_empty());
                    piece_length |= key == b"piece length"
                        && value
                            .strip_prefix(b"i")
                            .and_then(|number| {
                                let end = number.iter().take(16).position(|byte| *byte == b'e')?;
                                std::str::from_utf8(&number[..end])
                                    .ok()?
                                    .parse::<u64>()
                                    .ok()
                            })
                            .is_some_and(|length| length > 0);
                    pieces |= (key == b"pieces"
                        && bencode_length(value)
                            .is_some_and(|(len, _)| len > 0 && len.is_multiple_of(20)))
                        || (key == b"meta version" && value.starts_with(b"i2e"));
                    if name && piece_length && pieces {
                        return Some(true);
                    }
                    info = skip_value(value, 0)?;
                }
                return Some(false);
            }
            data = skip_value(rest, 0)?;
        }
        Some(false)
    }
    probe(data).unwrap_or_default()
}

fn bencode_string(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = bencode_length(data)?;
    rest.split_at_checked(length)
}

fn bencode_length(data: &[u8]) -> Option<(usize, &[u8])> {
    let colon = data.iter().take(11).position(|byte| *byte == b':')?;
    if colon == 0 || !data[..colon].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let length = std::str::from_utf8(&data[..colon])
        .ok()?
        .parse::<usize>()
        .ok()?;
    Some((length, data.get(colon + 1..)?))
}

fn skip_value(data: &[u8], depth: usize) -> Option<&[u8]> {
    if depth >= 12 {
        return None;
    }
    match data.first()? {
        b'i' => data
            .iter()
            .position(|byte| *byte == b'e')
            .and_then(|end| data.get(end + 1..)),
        b'l' | b'd' => {
            let mut rest = data.get(1..)?;
            while !rest.starts_with(b"e") {
                rest = skip_value(rest, depth + 1)?;
            }
            rest.get(1..)
        }
        _ => bencode_string(data).map(|(_, rest)| rest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn does_not_treat_plain_playlists_and_xml_examples_as_media() {
        assert_eq!(signature(b"#EXTM3U\nsong.mp3\n"), None);
        assert_eq!(
            signature(b"<?xml version='1.0'?><!-- <MPD> --><note>example</note>"),
            None
        );
        assert_eq!(
            signature(b"<!-- demo -->\n<!DOCTYPE html><head><title>Test</title>"),
            Some(Signature::Html)
        );
        assert_eq!(
            signature(b"<MPD xmlns='urn:mpeg:dash:schema:mpd:2011'>"),
            Some(Signature::Dash)
        );
        assert_eq!(
            signature(b"random d4:infod4:name1:a12:piece lengthi1e6:pieces20:hash"),
            None
        );
    }
}
