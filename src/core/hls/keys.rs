use std::{collections::HashMap, rc::Rc};

use m3u8_rs::MediaPlaylist;
use url::Url;

use crate::core::segments::{Cipher, Key, Protection, resource_url};

#[derive(Clone)]
struct Rule {
    key: Rc<Key>,
    iv: Option<[u8; 16]>,
}

pub(super) struct Rules {
    media: Vec<Option<Rule>>,
    maps: Vec<Option<Rule>>,
}

pub(super) fn read(base: &Url, text: &str) -> Result<Option<(String, Rules)>, String> {
    if !text
        .lines()
        .any(|line| line.trim().starts_with("#EXT-X-KEY:"))
    {
        return Ok(None);
    }
    if !cfg!(windows) {
        return Err("此平台需要兼容模式处理加密 HLS".to_owned());
    }
    let mut clean = String::with_capacity(text.len());
    let mut rules = Rules {
        media: Vec::new(),
        maps: Vec::new(),
    };
    let mut active = None;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(attributes) = line.strip_prefix("#EXT-X-KEY:") {
            active = parse(base, attributes)?;
            continue;
        }
        if line.starts_with("#EXT-X-MAP:") {
            rules.maps.push(active.clone());
        }
        if !line.is_empty() && !line.starts_with('#') {
            rules.media.push(active.clone());
        }
        clean.push_str(raw);
        clean.push('\n');
    }
    Ok(Some((clean, rules)))
}

impl Rules {
    pub(super) fn plan(&self, list: &MediaPlaylist) -> Result<Option<Protection>, String> {
        if self.media.len() != list.segments.len()
            || self.maps.len()
                != list
                    .segments
                    .iter()
                    .filter(|segment| segment.map.is_some())
                    .count()
        {
            return Err("加密 HLS 的密钥与分片声明不一致".to_owned());
        }
        let initialization = match self.maps.first() {
            Some(Some(rule)) => {
                if self.maps[1..].iter().any(|other| {
                    other.as_ref().is_none_or(|other| {
                        !Rc::ptr_eq(&other.key, &rule.key) || other.iv != rule.iv
                    })
                }) {
                    return Err("HLS 初始化段更换了密钥，需要兼容模式".to_owned());
                }
                let iv = rule.iv.ok_or("加密的 HLS 初始化段需要显式 IV")?;
                Some(Cipher {
                    key: rule.key.clone(),
                    iv,
                })
            }
            _ => {
                if self.maps.iter().any(Option::is_some) {
                    return Err("HLS 初始化段更换了密钥，需要兼容模式".to_owned());
                }
                None
            }
        };
        let segments = self
            .media
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let Some(rule) = rule else {
                    return Ok(None);
                };
                let iv = match rule.iv {
                    Some(iv) => iv,
                    None => {
                        let sequence = list
                            .media_sequence
                            .checked_add(index as u64)
                            .ok_or("HLS 媒体序号溢出")?;
                        u128::from(sequence).to_be_bytes()
                    }
                };
                Ok(Some(Cipher {
                    key: rule.key.clone(),
                    iv,
                }))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if initialization.is_none() && segments.iter().all(Option::is_none) {
            return Ok(None);
        }
        Ok(Some(Protection {
            initialization,
            segments,
        }))
    }
}

fn parse(base: &Url, source: &str) -> Result<Option<Rule>, String> {
    let mut fields = attributes(source).ok_or("HLS 密钥属性无效")?;
    match fields.remove("METHOD") {
        Some(("NONE", false)) if fields.is_empty() => return Ok(None),
        Some(("AES-128", false)) => {}
        _ => return Err("此 HLS 保护方式需要兼容模式".to_owned()),
    }
    if fields
        .remove("KEYFORMAT")
        .is_some_and(|value| value != ("identity", true))
        || fields
            .remove("KEYFORMATVERSIONS")
            .is_some_and(|value| value != ("1", true))
    {
        return Err("此 HLS 密钥格式需要兼容模式".to_owned());
    }
    let (uri, _) = fields
        .remove("URI")
        .filter(|(uri, quoted)| *quoted && !uri.is_empty())
        .ok_or("HLS AES-128 未提供密钥地址")?;
    let iv = match fields.remove("IV") {
        Some((hex, false)) => Some(parse_iv(hex).ok_or("HLS AES-128 IV 无效")?),
        Some(_) => return Err("HLS AES-128 IV 无效".to_owned()),
        None => None,
    };
    if !fields.is_empty() {
        return Err("HLS 密钥使用了未知属性，需要兼容模式".to_owned());
    }
    let uri = resource_url(base, uri)?;
    Ok(Some(Rule {
        key: Rc::new(Key::new(uri)),
        iv,
    }))
}

fn attributes(mut source: &str) -> Option<HashMap<&str, (&str, bool)>> {
    let mut fields = HashMap::new();
    while !source.is_empty() {
        let (name, value) = source.split_once('=')?;
        let name = name.trim();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'-')
        {
            return None;
        }
        let value = value.trim_start();
        let (value, rest, quoted) = if let Some(value) = value.strip_prefix('"') {
            let (inside, rest) = value.split_once('"')?;
            (inside, rest.trim_start(), true)
        } else {
            let end = value.find(',').unwrap_or(value.len());
            (value[..end].trim_end(), &value[end..], false)
        };
        if value.is_empty() || fields.insert(name, (value, quoted)).is_some() {
            return None;
        }
        if rest.is_empty() {
            break;
        }
        source = rest.strip_prefix(',')?.trim_start();
        if source.is_empty() {
            return None;
        }
    }
    Some(fields)
}

fn parse_iv(text: &str) -> Option<[u8; 16]> {
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))?;
    if !(1..=32).contains(&hex.len()) {
        return None;
    }
    let mut iv = [0; 16];
    for (index, digit) in hex.bytes().enumerate() {
        let position = 32 - hex.len() + index;
        let digit = (digit as char).to_digit(16)? as u8;
        iv[position / 2] |= if position.is_multiple_of(2) {
            digit << 4
        } else {
            digit
        };
    }
    Some(iv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_tags_check_format_and_preserve_quoted_url_values() {
        let base = Url::parse("https://example.invalid/hls/list.m3u8").unwrap();
        let fields =
            attributes(r#"METHOD=AES-128,URI="key?x=1,2&y=3",KEYFORMAT="identity""#).unwrap();
        assert_eq!(fields["URI"], ("key?x=1,2&y=3", true));
        assert!(parse(&base, r#"METHOD=AES-128,URI="k",KEYFORMAT="unsupported""#).is_err());
        assert!(parse(&base, r#"METHOD=SAMPLE-AES,URI="k""#).is_err());
        assert!(matches!(parse(&base, "METHOD=NONE"), Ok(None)));
        assert_eq!(parse_iv("0xABC"), Some(0xABCu128.to_be_bytes()));
        assert_eq!(parse_iv("0x"), None);
    }

    #[cfg(windows)]
    #[test]
    fn scope_tracks_iv_rotation_map_and_plain_segments() {
        let base = Url::parse("https://example.invalid/hls/list.m3u8").unwrap();
        let text = r#"#EXTM3U
#EXT-X-TARGETDURATION:1
#EXT-X-MEDIA-SEQUENCE:29
#EXT-X-KEY:METHOD=AES-128,URI="init.key",IV=0x7
#EXT-X-MAP:URI="init.mp4"
#EXT-X-KEY:METHOD=AES-128,URI="media.key"
#EXTINF:1,
a.m4s
#EXTINF:1,
b.m4s
#EXT-X-KEY:METHOD=NONE
#EXTINF:1,
c.m4s
#EXT-X-ENDLIST"#;
        let (clean, rules) = read(&base, text).unwrap().unwrap();
        let (_, list) = m3u8_rs::parse_media_playlist(clean.as_bytes()).unwrap();
        let plan = rules.plan(&list).unwrap().unwrap();
        let a = plan.segments[0].as_ref().unwrap();
        let b = plan.segments[1].as_ref().unwrap();
        assert_eq!(plan.initialization.unwrap().iv, 7u128.to_be_bytes());
        assert_eq!(a.iv, 29u128.to_be_bytes());
        assert_eq!(b.iv, 30u128.to_be_bytes());
        assert!(Rc::ptr_eq(&a.key, &b.key));
        assert!(plan.segments[2].is_none());
        let invalid = text.replace(",IV=0x7", "");
        let (_, invalid) = read(&base, &invalid).unwrap().unwrap();
        assert!(invalid.plan(&list).is_err());
    }
}
